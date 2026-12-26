//! The invariant, against a function that behaves like the real one: whatever the
//! files, blocks, page size, restarts and failures, every row is delivered once.

use super::*;
use crate::audit_paths::{
    AuditDiscovery, AuditEntry, AuditPathSetting, MultiPathConfig, MultiPathSource,
};
use crate::exclusions::glob_matches;
use crate::pb::{ExclusionCondition, ExclusionRule};
use crate::source::{Source, SourceError};
use crate::sqlserver::{Secret, SqlConnection};
use crate::sqlserver_cursor::StartFrom;
use crate::sqlserver_cursor::{Facts, Stage, Staged};
use crate::sqlserver_files::{Folder, Listed, Listing, Tracker};
use crate::turn::{PathReader, Turn};
use chrono::NaiveDate;
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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

impl SimRow {
    fn principal(&self) -> String {
        format!("u{}", self.id % 3)
    }

    fn object(&self) -> String {
        format!("o{}", self.id % 5)
    }
}

/// No rule, or up to two rules of two conditions each.
fn random_rules(rng: &mut Rng) -> Vec<ExclusionRule> {
    let condition = |field: &str, pattern: String| ExclusionCondition {
        field: field.into(),
        pattern,
    };
    (0..rng.below(3))
        .map(|i| ExclusionRule {
            id: i.to_string(),
            field: String::new(),
            pattern: String::new(),
            conditions: vec![
                condition("principal", format!("u{}", rng.below(3))),
                condition("object", format!("o{}", rng.below(5))),
            ],
        })
        .collect()
}

/// Every row no rule ever kept out was delivered, and no row twice.
fn assert_once(got: &[u64], all: &[u64], hidden: &HashSet<u64>, what: &str) {
    let mut unique = got.to_vec();
    unique.sort_unstable();
    unique.dedup();
    let twice = got.len() - unique.len();
    let missing = all
        .iter()
        .filter(|id| !hidden.contains(id) && !unique.contains(id))
        .count();
    let unknown = unique.iter().filter(|id| !all.contains(id)).count();
    assert!(
        missing == 0 && twice == 0 && unknown == 0,
        "{what}: {} delivered of {}, {missing} missing, {twice} twice, {unknown} foreign",
        got.len(),
        all.len()
    );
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
    /// The file the reads are restricted to.
    only: Option<String>,
    /// The folder can be listed.
    listable: bool,
    /// server_instance_name by file; "SRV" when not said.
    servers: BTreeMap<String, String>,
    /// Files an audit of this instance is writing.
    writing: Vec<String>,
    /// Rows an exclusion rule drops in SQL Server.
    excluded: Vec<u64>,
    /// Exclusion rules SQL Server applies to the rows of a read.
    rules: Vec<ExclusionRule>,
    /// Rows a rule kept out of some read.
    hidden: Mutex<HashSet<u64>>,
    /// The most rule conditions a page query takes, and what SQL Server answers
    /// above it.
    capacity: Option<(usize, &'static str)>,
    /// What every page query answers, with rules or without.
    failing: Option<&'static str>,
    /// Page queries answered with `capacity`'s error.
    rejected: usize,
    fit: RuleFit,
    /// Queries asking whose a file is.
    asked: usize,
    /// Folder listings made.
    listed: usize,
    /// Milliseconds since the start of the test.
    clock: i64,
    /// What is wrong with the next listings.
    fault: Fault,
    /// The listing before this one, for a late answer.
    seen: Option<Listing>,
    /// Every poll of the folder takes this long per file read.
    slow_ms: i64,
    /// RESERVE_DISK_SPACE: a written file is preallocated and truncated on close.
    reserve: bool,
    /// Last write of each file, whole seconds.
    written_at: BTreeMap<String, i64>,
    /// Asking whose this file is times out.
    hung: Option<String>,
    /// Block queries made.
    looked: usize,
    /// Deleted after it was listed, right before it is first read.
    vanish: Option<String>,
    names: Vec<String>,
}

/// How an answer about the folder can be wrong.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Fault {
    #[default]
    None,
    Failed,
    Unsupported,
    Empty,
    /// Some files are left out.
    Partial,
    /// The written files cannot be asked.
    NoStatus,
    /// Only some of them are named.
    PartStatus,
    /// The answer of the poll before.
    Late,
    /// Sizes and times do not move.
    Stale,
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
    /// Whether some rule has every condition matching the row.
    fn hides(rules: &[ExclusionRule], row: &SimRow) -> bool {
        rules.iter().any(|rule| {
            rule.conditions.iter().all(|c| {
                let value = match c.field.as_str() {
                    "principal" => row.principal(),
                    _ => row.object(),
                };
                glob_matches(&c.pattern, &value)
            })
        })
    }

    /// The rows of a page read: after the cursor and not excluded.
    fn page_rows(&self, at: &Cursor, rules: &[ExclusionRule]) -> Vec<(&str, i64, &SimRow)> {
        let mut rows = self.after(at);
        rows.retain(|(_, _, row)| {
            if Self::hides(rules, row) {
                self.hidden.lock().unwrap().insert(row.id);
                return false;
            }
            !self.excluded.contains(&row.id)
        });
        rows
    }

    /// What SQL Server 2022 answers for a file that is gone: no row and no
    /// error, unless an offset is given.
    fn gone(&self, at: &Cursor) -> Result<(), ReadError> {
        match &self.only {
            Some(file) if !self.files.contains_key(file) && at.resume.is_some() => Err(
                ReadError::Retry("error 33225: the initial offset is not valid".into()),
            ),
            _ => Ok(()),
        }
    }

    /// Rows after the block `resume`, as the function returns them.
    fn after(&self, at: &Cursor) -> Vec<(&str, i64, &SimRow)> {
        let resume = at
            .resume
            .as_ref()
            .map(|b| (file_key(&b.file), b.file.as_str(), b.offset));
        let mut out: Vec<(&str, i64, &SimRow)> = self
            .files
            .iter()
            .filter(|(file, _)| self.only.as_ref().map_or(true, |only| only == *file))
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
            "server_principal_name" => wide(&row.principal()),
            "object_name" => wide(&row.object()),
            _ => wide(&row.id.to_string()),
        }
    }
}

impl Sim {
    /// One page query with `rules` in its WHERE.
    fn query(
        &mut self,
        at: &Cursor,
        skip: usize,
        take: usize,
        column: Option<&'static str>,
        rules: &[ExclusionRule],
    ) -> Result<Vec<Cells>, ReadError> {
        self.reads += 1;
        if let Some(error) = self.failing {
            return Err(ReadError::Retry(error.into()));
        }
        let conditions: usize = rules.iter().map(|r| r.conditions.len()).sum();
        if let Some((_, error)) = self.capacity.filter(|(most, _)| conditions > *most) {
            self.rejected += 1;
            return Err(ReadError::Retry(error.into()));
        }
        self.gone(at)?;
        if self.transient > 0 {
            self.transient -= 1;
            self.broken = true;
            return Err(ReadError::Decode("Never got DONE token".into()));
        }
        assert!(!self.broken, "a failed connection was reused");
        let page: Vec<_> = self
            .page_rows(at, rules)
            .into_iter()
            .skip(skip)
            .take(take)
            .collect();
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
}

struct SimPage<'a> {
    sim: &'a mut Sim,
    at: &'a Cursor,
    skip: usize,
    take: usize,
    column: Option<&'static str>,
}

impl RuledRead for SimPage<'_> {
    async fn rows(&mut self, rules: &[ExclusionRule]) -> Result<Vec<Cells>, ReadError> {
        // Each attempt is made on a new connection.
        self.sim.broken = false;
        self.sim
            .query(self.at, self.skip, self.take, self.column, rules)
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
        let rules = self.rules.clone();
        let mut fit = std::mem::take(&mut self.fit);
        let mut page = SimPage {
            sim: self,
            at,
            skip,
            take,
            column,
        };
        let first = skip == 0 && column.is_none();
        let rows = read_fitting(&mut fit, &mut page, &rules, first).await;
        self.fit = fit;
        rows
    }

    async fn newest(&mut self, at: &Cursor) -> Result<Vec<(Block, i64)>, ReadError> {
        self.looked += 1;
        self.gone(at)?;
        let mut blocks: Vec<(Block, i64)> = Vec::new();
        // Positions are never filtered by exclusions.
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

    /// Every row in the files was delivered exactly once, unless excluded.
    fn check(&self, what: &str) {
        let wanted: Vec<u64> = self
            .sim
            .files
            .values()
            .flatten()
            .flat_map(|(_, rows)| rows.iter().map(|r| r.id))
            .collect();
        let got: Vec<u64> = self
            .events
            .iter()
            .map(|e| {
                let raw: serde_json::Value = serde_json::from_str(&e.raw).unwrap();
                raw["statement"].as_str().unwrap().parse().unwrap()
            })
            .collect();
        assert_once(&got, &wanted, &self.sim.hidden.lock().unwrap(), what);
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
    let mut excluded = 0;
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
            if rng.below(3) == 0 {
                run.sim.rules = random_rules(&mut rng);
                run.sim.capacity = (rng.below(4) == 0).then_some((2, TOO_COMPLEX));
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
        // Removing the rules repeats nothing that was already delivered.
        run.sim.rules.clear();
        run.drain().await;
        run.check(&format!("seed {seed}"));
        excluded += run.sim.hidden.lock().unwrap().len();
        // Only the rows that cannot be decoded are marked.
        for event in &run.events {
            let raw: serde_json::Value = serde_json::from_str(&event.raw).unwrap();
            let id: u64 = raw["statement"].as_str().unwrap().parse().unwrap();
            let poisoned = run
                .sim
                .files
                .values()
                .flatten()
                .flat_map(|(_, rows)| rows)
                .any(|r| r.id == id && !r.poison.is_empty());
            assert_eq!(
                raw.get("unreadable").is_some(),
                poisoned,
                "seed {seed} row {id}"
            );
        }
    }
    assert!(excluded > 0, "no rule ever excluded a row");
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
    assert_eq!(bad[0].principal, "u2");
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

impl Folder for Sim {
    async fn list(&mut self) -> Result<Option<Listing>, ReadError> {
        self.listed += 1;
        if !self.listable {
            return Ok(None);
        }
        let mut listing = Listing {
            files: self
                .files
                .iter()
                .map(|(path, blocks)| {
                    let rows: i64 = blocks.iter().map(|(_, r)| r.len() as i64).sum();
                    let size = match (self.reserve, self.writing.contains(path)) {
                        (true, true) => 2_097_152,
                        (true, false) => 1_843_200,
                        (false, _) => (rows * 100 / 4_096 + 1) * 4_096,
                    };
                    Listed {
                        path: path.clone(),
                        facts: Some(Facts {
                            size,
                            // As on Linux.
                            created: "1601-01-01T00:00:00".into(),
                            written: self.written_at.get(path).unwrap_or(&0).to_string(),
                        }),
                    }
                })
                .collect(),
            current: Some(self.writing.clone()),
            problem: None,
        };
        match self.fault {
            Fault::None => {}
            Fault::Failed => return Err(ReadError::Retry("deadlock victim".into())),
            Fault::Unsupported => return Ok(None),
            Fault::Empty => listing.files.clear(),
            Fault::Partial => listing.files = listing.files.into_iter().step_by(2).collect(),
            Fault::NoStatus => {
                listing.current = None;
                listing.problem = Some("permission denied".into());
            }
            Fault::PartStatus => {
                listing.current = Some(self.writing.iter().skip(1).cloned().collect())
            }
            Fault::Late => return Ok(Some(self.seen.clone().unwrap_or(listing))),
            Fault::Stale => {
                for file in &mut listing.files {
                    file.facts = self
                        .seen
                        .as_ref()
                        .and_then(|s| s.files.iter().find(|f| f.path == file.path))
                        .and_then(|f| f.facts.clone())
                        .or_else(|| file.facts.clone());
                }
            }
        }
        self.seen = Some(listing.clone());
        Ok(Some(listing))
    }

    async fn server_names(&mut self) -> Result<Vec<String>, ReadError> {
        Ok(self.names.clone())
    }

    async fn instance_of(&mut self, file: &str) -> Result<Option<String>, ReadError> {
        self.asked += 1;
        if self.hung.as_deref() == Some(file) {
            return Err(ReadError::Retry("query timed out".into()));
        }
        let has_rows = self
            .files
            .get(file)
            .is_some_and(|blocks| blocks.iter().any(|(_, rows)| !rows.is_empty()));
        Ok(has_rows.then(|| self.server_of(file)))
    }

    fn target(&mut self, file: Option<&str>) {
        self.only = file.map(str::to_string);
        if file.is_some() && self.only == self.vanish {
            self.files.remove(&self.vanish.take().unwrap_or_default());
        }
        if file.is_some() {
            self.clock += self.slow_ms;
        }
    }

    fn now_ms(&self) -> i64 {
        1_000_000 + self.clock
    }
}

impl Sim {
    fn server_of(&self, file: &str) -> String {
        self.servers
            .get(file)
            .cloned()
            .unwrap_or_else(|| "SRV".into())
    }
}

/// An agent over a folder that several audits and servers write.
struct Agent {
    run: Run,
    tracker: Tracker,
    /// The file each audit of this instance writes.
    writing: BTreeMap<u64, String>,
    next_id: u64,
    foreign: Vec<u64>,
    /// What controld stored: by sequence number, the first row to use it.
    stored: BTreeMap<u64, u64>,
    /// The batch to send again after a restart.
    staged: Option<Staged>,
    /// The last poll left work.
    full: bool,
    warned: Vec<String>,
    /// Audits whose next file is not created yet.
    lazy: std::collections::BTreeSet<u64>,
    clock_of_files: u64,
}

/// Where the process dies in one poll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Crash {
    No,
    BeforeStaging,
    BeforeBuffering,
    /// Half of the batch reached the buffer.
    Buffering,
    BeforeCommit,
    /// The position was saved and the batch file not removed.
    Committing,
}

/// `<audit>_<guid>_0_<time>.sqlaudit`.
fn audit_file(audit: u64, time: u64) -> String {
    format!("D:\\Audit\\a{audit}_GUID{audit}_0_{time}.sqlaudit")
}

impl Agent {
    fn new(batch: usize) -> Self {
        let mut run = Run::new(batch);
        run.sim.listable = true;
        run.sim.names = vec!["SRV".into()];
        Self {
            run,
            tracker: Tracker::default(),
            writing: BTreeMap::new(),
            next_id: 0,
            foreign: Vec::new(),
            stored: BTreeMap::new(),
            staged: None,
            full: false,
            warned: Vec::new(),
            lazy: std::collections::BTreeSet::new(),
            clock_of_files: 0,
        }
    }

    /// The audit starts a file named after `time`, which closes its last one.
    fn roll(&mut self, audit: u64, time: u64) {
        let file = audit_file(audit, time);
        self.run.sim.files.entry(file.clone()).or_default();
        self.run
            .sim
            .servers
            .insert(file.clone(), self.run.sim.names[0].clone());
        self.writing.insert(audit, file);
        self.run.sim.writing = self.writing.values().cloned().collect();
    }

    fn drop_audit(&mut self, audit: u64) {
        self.writing.remove(&audit);
        self.run.sim.writing = self.writing.values().cloned().collect();
    }

    /// SQL Server restarts: no audit has a file until its next record.
    fn restart_sql(&mut self) {
        self.lazy.extend(self.writing.keys().copied());
        self.writing.clear();
        self.run.sim.writing.clear();
    }

    fn write(&mut self, audit: u64, rows: u64, new_block: bool) {
        if rows > 0 && self.lazy.remove(&audit) {
            self.clock_of_files += 13;
            self.roll(audit, 100_000 + self.clock_of_files);
        }
        let Some(file) = self.writing.get(&audit).cloned() else {
            return;
        };
        if rows > 0 {
            let second = self.run.sim.clock / 1_000;
            self.run.sim.written_at.insert(file.clone(), second);
        }
        for i in 0..rows {
            let blocks = self.run.sim.files.get_mut(&file).unwrap();
            if (i == 0 && new_block) || blocks.is_empty() {
                let offset = blocks.last().map_or(3_584, |(o, _)| o + 4_096);
                blocks.push((offset, Vec::new()));
            }
            let id = self.next_id;
            self.next_id += 1;
            blocks.last_mut().unwrap().1.push(row(id, id / 3));
        }
    }

    /// Records of another server that shares the folder, or copied from one.
    fn write_foreign(&mut self, file: &str, rows: u64) {
        self.run.sim.servers.insert(file.into(), "OTHER".into());
        let blocks = self.run.sim.files.entry(file.into()).or_default();
        let offset = blocks.last().map_or(3_584, |(o, _)| o + 4_096);
        let ids: Vec<u64> = (0..rows)
            .map(|i| 1_000_000 + self.foreign.len() as u64 + i)
            .collect();
        self.foreign.extend(&ids);
        blocks.push((offset, ids.iter().map(|id| row(*id, 1)).collect()));
    }

    async fn poll(&mut self, commit: bool) -> Result<usize, String> {
        let poll = self
            .tracker
            .poll(
                &mut self.run.sim,
                &self.run.cursor,
                self.run.batch,
                "i",
                &[],
            )
            .await;
        self.run.sim.broken = false;
        let poll = poll?;
        self.full = poll.full;
        if !commit {
            return Ok(0);
        }
        self.warned.extend(poll.warnings.clone());
        self.run.cursor = poll.next;
        let n = poll.events.len();
        self.run.events.extend(poll.events);
        Ok(n)
    }

    fn restart(&mut self) {
        self.run.restart();
        self.tracker = Tracker::default();
    }

    async fn drain(&mut self) {
        let mut idle = 0;
        for _ in 0..3_000 {
            self.run.sim.clock += 60_000;
            match self.poll(true).await {
                Ok(0) if !self.full => idle += 1,
                _ => idle = 0,
            }
            // Enough for a file to be read, seen closed and finished.
            if idle == 25 {
                return;
            }
        }
        panic!("did not settle");
    }

    fn delivered(&self) -> Vec<u64> {
        let mut ids: Vec<u64> = self
            .run
            .events
            .iter()
            .map(|e| {
                let raw: serde_json::Value = serde_json::from_str(&e.raw).unwrap();
                raw["statement"].as_str().unwrap().parse().unwrap()
            })
            .collect();
        ids.sort_unstable();
        ids
    }

    fn state(&self) -> std::path::PathBuf {
        self.run.state.path().join("c.cursor")
    }

    /// Emulates the `.recover` marker at startup: positions are reset, the
    /// sequence and server names kept, and the recovery pass turns on.
    fn begin_recovery(&mut self) {
        self.run.cursor = Cursor {
            sequence: self.run.cursor.sequence,
            server_names: std::mem::take(&mut self.run.cursor.server_names),
            recovering: true,
            ..Cursor::default()
        };
        self.tracker = Tracker::default();
    }

    /// The agent's loop with its real files: read, stage, buffer, commit. The
    /// buffer is durable, so what reaches it reaches controld. Returns how many
    /// events the poll had.
    async fn step(&mut self, crash: Crash) -> usize {
        let state = self.state();
        let staged = match self.staged.clone() {
            Some(staged) => staged,
            None => {
                let poll = self
                    .tracker
                    .poll(
                        &mut self.run.sim,
                        &self.run.cursor,
                        self.run.batch,
                        "i",
                        &[],
                    )
                    .await;
                self.run.sim.broken = false;
                let Ok(poll) = poll else { return 0 };
                if crash != Crash::BeforeStaging {
                    self.warned.extend(poll.warnings.clone());
                }
                if poll.events.is_empty() {
                    self.run.cursor = poll.next;
                    self.run.cursor.save(&state).unwrap();
                    return 0;
                }
                if crash == Crash::BeforeStaging {
                    self.die();
                    return 0;
                }
                let staged = Staged {
                    next: poll.next,
                    events: poll.events,
                };
                staged.stage(&state, &self.run.cursor).unwrap();
                staged
            }
        };
        self.staged = Some(staged.clone());
        let count = staged.events.len();
        if crash == Crash::BeforeBuffering {
            self.die();
            return count;
        }
        let buffered = if crash == Crash::Buffering {
            count / 2
        } else {
            count
        };
        for event in staged.events.iter().take(buffered) {
            let raw: serde_json::Value = serde_json::from_str(&event.raw).unwrap();
            let id = raw["statement"].as_str().unwrap().parse().unwrap();
            self.stored.entry(event.sequence_no).or_insert(id);
        }
        match crash {
            Crash::Buffering | Crash::BeforeCommit => self.die(),
            Crash::Committing => {
                staged.next.save(&state).unwrap();
                self.die();
            }
            _ => {
                staged.commit(&state).unwrap();
                self.run.cursor = staged.next;
                self.staged = None;
            }
        }
        count
    }

    /// Only the files of the agent survive.
    fn die(&mut self) {
        let state = self.state();
        self.tracker = Tracker::default();
        self.run.cursor = Cursor::load(&state).unwrap();
        self.staged = Staged::recover(&state, &self.run.cursor).unwrap().0;
    }

    async fn settle_down(&mut self) {
        let mut idle = 0;
        for _ in 0..3_000 {
            self.run.sim.clock += 60_000;
            match self.step(Crash::No).await {
                0 => idle += 1,
                _ => idle = 0,
            }
            if idle == 25 {
                return;
            }
        }
        panic!("did not settle");
    }

    /// controld holds every row of this instance once, unless excluded.
    fn check_stored(&self, what: &str) {
        let got: Vec<u64> = self.stored.values().copied().collect();
        let wanted: Vec<u64> = (0..self.next_id).collect();
        assert_once(&got, &wanted, &self.run.sim.hidden.lock().unwrap(), what);
    }

    /// Every row of this instance exactly once unless excluded, and no other.
    fn check(&self, what: &str) {
        let wanted: Vec<u64> = (0..self.next_id).collect();
        let hidden = self.run.sim.hidden.lock().unwrap();
        assert_once(&self.delivered(), &wanted, &hidden, what);
    }
}

#[tokio::test]
async fn two_audits_in_one_folder_lose_nothing() {
    let mut agent = Agent::new(5);
    agent.roll(1, 100);
    agent.roll(2, 200);
    for _ in 0..4 {
        agent.write(1, 7, true);
        agent.write(2, 7, true);
        agent.drain().await;
    }
    agent.drain().await;
    agent.check("two audits");
}

#[tokio::test]
async fn a_clock_step_back_and_a_recreated_audit_lose_nothing() {
    let mut agent = Agent::new(4);
    agent.roll(1, 500);
    agent.write(1, 9, true);
    agent.drain().await;
    // The clock went back: the next file has an earlier name.
    agent.roll(1, 300);
    agent.write(1, 9, true);
    agent.drain().await;
    // Dropped and created again, the old files still read to their end.
    agent.write(1, 3, true);
    agent.drop_audit(1);
    agent.roll(2, 100);
    agent.write(2, 5, true);
    agent.drain().await;
    agent.check("clock step and recreation");
}

#[tokio::test]
async fn files_of_another_server_are_never_delivered() {
    let mut agent = Agent::new(4);
    agent.roll(1, 100);
    agent.write(1, 6, true);
    agent.write_foreign(&audit_file(7, 50), 5);
    agent.write_foreign(&audit_file(7, 900), 5);
    agent.drain().await;
    agent.write_foreign(&audit_file(7, 900), 5);
    agent.drain().await;
    agent.check("foreign files");
}

#[tokio::test]
async fn a_renamed_server_keeps_reading_its_own_files() {
    let mut agent = Agent::new(50);
    agent.roll(1, 100);
    agent.write(1, 4, true);
    agent.drain().await;
    agent.run.sim.names = vec!["NEW".into()];
    agent.write(1, 4, true);
    agent.drop_audit(1);
    agent.roll(2, 200);
    agent.write(2, 4, true);
    agent.drain().await;
    agent.check("renamed");
}

#[tokio::test]
async fn a_file_removed_before_its_end_is_reported_and_a_finished_one_is_not() {
    let mut agent = Agent::new(3);
    agent.roll(1, 100);
    agent.write(1, 2, true);
    agent.drain().await;
    agent.roll(1, 200);
    agent.write(1, 10, true);
    agent.drain().await;
    agent.run.sim.files.remove(&audit_file(1, 100));
    let poll = agent
        .tracker
        .poll(&mut agent.run.sim, &agent.run.cursor, 3, "i", &[])
        .await
        .unwrap();
    assert!(poll.warnings.is_empty(), "{:?}", poll.warnings);
    agent.roll(1, 300);
    agent.write(1, 20, true);
    let _ = agent.poll(true).await;
    agent.run.sim.files.remove(&audit_file(1, 300));
    agent.warned.clear();
    // Missing once may be a short listing; missing for a minute is gone.
    let _ = agent.poll(true).await;
    assert!(agent.warned.is_empty(), "{:?}", agent.warned);
    agent.run.sim.clock += 61_000;
    let _ = agent.poll(true).await;
    let _ = agent.poll(true).await;
    assert!(agent.warned.len() == 1 && agent.warned[0].contains("_300.sqlaudit"));
}

#[tokio::test]
async fn the_state_keeps_only_files_that_exist() {
    let mut agent = Agent::new(50);
    for time in 1..=200 {
        agent.roll(1, time);
        agent.write(1, 1, true);
        if time % 20 == 0 {
            agent.drain().await;
        }
        if time > 10 {
            agent.run.sim.files.remove(&audit_file(1, time - 10));
        }
        let _ = agent.poll(true).await;
    }
    agent.drain().await;
    agent.check("rolled over files");
    // Positions of removed files are kept for a day.
    agent.run.sim.clock += 25 * 60 * 60_000;
    let _ = agent.poll(true).await;
    let files = agent.run.cursor.files.as_ref().unwrap();
    assert!(files.len() <= 11 && files.values().all(|f| f.done.len() <= 1));
}

#[tokio::test]
async fn reading_mode_marks_whole_pattern_until_files_are_listed() {
    let mut agent = Agent::new(10);
    agent.run.sim.listable = false;
    agent.roll(1, 100);
    agent.write(1, 2, true);
    let pattern = agent
        .tracker
        .poll(&mut agent.run.sim, &agent.run.cursor, 10, "i", &[])
        .await
        .unwrap();
    assert!(pattern.whole_pattern, "pattern read was not flagged");
    agent.run.cursor = pattern.next;
    agent.run.sim.listable = true;
    let by_file = agent
        .tracker
        .poll(&mut agent.run.sim, &agent.run.cursor, 10, "i", &[])
        .await
        .unwrap();
    assert!(
        !by_file.whole_pattern,
        "per-file read was flagged as pattern"
    );
    agent.run.cursor = by_file.next;
    let again = agent
        .tracker
        .poll(&mut agent.run.sim, &agent.run.cursor, 10, "i", &[])
        .await
        .unwrap();
    assert!(!again.whole_pattern, "per-file poll stayed flagged");
}

#[tokio::test]
async fn without_a_listing_the_pattern_is_still_read() {
    let mut agent = Agent::new(4);
    agent.run.sim.listable = false;
    agent.roll(1, 100);
    agent.write(1, 9, true);
    agent.drain().await;
    agent.roll(1, 200);
    agent.write(1, 9, true);
    agent.drain().await;
    agent.check("no listing");
}

#[tokio::test]
async fn several_audits_and_servers_whatever_happens() {
    for seed in 0..60 {
        let mut rng = Rng(seed);
        let mut agent = Agent::new(1 + usize::try_from(rng.below(10)).unwrap());
        let mut clock = 1_000;
        let mut created = 1;
        agent.roll(1, clock);
        for _ in 0..14 {
            let audits: Vec<u64> = agent.writing.keys().copied().collect();
            for audit in &audits {
                agent.write(*audit, rng.below(9), rng.below(3) == 0);
            }
            if rng.below(3) == 0 {
                agent.run.sim.rules = random_rules(&mut rng);
                agent.run.sim.capacity = (rng.below(4) == 0).then_some((2, TOO_COMPLEX));
            }
            match rng.below(12) {
                0 => agent.restart(),
                1 => {
                    let _ = agent.poll(false).await;
                }
                2 | 3 => {
                    // Rollover, sometimes with the clock behind.
                    clock = if rng.below(4) == 0 {
                        clock - 37
                    } else {
                        clock + 11
                    };
                    let audit = audits[usize::try_from(rng.below(audits.len() as u64)).unwrap()];
                    // The audit flushes before it closes a file.
                    agent.write(audit, rng.below(4), true);
                    agent.roll(audit, clock);
                }
                4 if created < 4 => {
                    created += 1;
                    clock += 7;
                    agent.roll(created, clock);
                }
                5 if audits.len() > 1 => agent.drop_audit(audits[0]),
                6 => agent.write_foreign(&audit_file(9, 500 + rng.below(3) * 700), rng.below(6)),
                7 => {
                    // Rollover limit: a file read to its end is deleted.
                    agent.drain().await;
                    let written: Vec<String> = agent.writing.values().cloned().collect();
                    let old = agent
                        .run
                        .sim
                        .files
                        .keys()
                        .find(|f| !written.contains(f))
                        .cloned();
                    if let Some(old) = old {
                        if !agent
                            .run
                            .sim
                            .servers
                            .get(&old)
                            .is_some_and(|s| s == "OTHER")
                        {
                            agent.run.sim.files.remove(&old);
                        }
                    }
                }
                _ => {}
            }
            let _ = agent.poll(true).await;
        }
        agent.drain().await;
        agent.run.sim.rules.clear();
        agent.drain().await;
        agent.check(&format!("seed {seed}"));
    }
}

#[tokio::test]
async fn the_position_kept_before_is_adopted_without_repeats_or_loss() {
    // Read by the pattern, as 0.1.43 did, then by file.
    let mut agent = Agent::new(4);
    agent.run.sim.listable = false;
    agent.roll(1, 100);
    agent.write(1, 9, true);
    agent.roll(1, 200);
    agent.write(1, 9, true);
    agent.drain().await;
    agent.write(1, 5, false);
    agent.run.sim.listable = true;
    agent.restart();
    agent.drain().await;
    agent.check("adopted");
    let files = agent.run.cursor.files.clone().unwrap();
    assert_eq!(files[&audit_file(1, 100)].stage, Stage::Finished);
    // A rollback to the pattern sends nothing again.
    agent.run.sim.listable = false;
    agent.restart();
    agent.drain().await;
    agent.check("rolled back");
}

#[tokio::test]
async fn recovery_marks_the_whole_pass_and_clears_only_after_draining() {
    let mut agent = Agent::new(3);
    agent.roll(1, 100);
    agent.write(1, 8, true);
    agent.roll(2, 200);
    agent.write(2, 5, true);
    agent.run.cursor = Cursor {
        sequence: 10,
        server_names: vec!["SRV".into()],
        ..Cursor::default()
    };
    agent.begin_recovery();
    assert!(agent.run.cursor.recovering);

    let first = agent.poll(true).await.unwrap();
    assert!(first > 0);
    assert!(agent.run.events.iter().all(|e| e.recovered));
    assert!(agent.run.cursor.recovering, "cleared while rows remained");

    // No clock advance: recovery must not be postponed by quiet/idle backoff,
    // and must not clear before every file is drained.
    for _ in 0..100 {
        let at = agent.run.events.len();
        let n = agent.poll(true).await.unwrap();
        assert!(agent.run.events[at..].iter().all(|e| e.recovered));
        if !agent.run.cursor.recovering {
            assert_eq!(n, 0);
            assert_eq!(agent.run.events.len(), 13, "cleared before draining");
            break;
        }
        assert!(n > 0 || agent.full, "stalled while recovery was active");
    }
    assert!(!agent.run.cursor.recovering, "recovery did not finish");
    agent.check("recovery pass");

    // Rows arriving after the pass are normal events.
    agent.run.sim.clock += 60_000;
    agent.write(1, 2, true);
    let at = agent.run.events.len();
    for _ in 0..3 {
        let _ = agent.poll(true).await;
    }
    assert!(agent.run.events.len() > at);
    assert!(agent.run.events[at..].iter().all(|e| !e.recovered));
    agent.check("after recovery");
}

#[tokio::test]
async fn recovery_ignores_idle_backoff_for_files_that_got_new_rows() {
    let mut agent = Agent::new(2);
    agent.roll(1, 100);
    agent.write(1, 1, true);
    agent.roll(2, 200);
    agent.write(2, 5, true);
    agent.run.cursor = Cursor {
        server_names: vec!["SRV".into()],
        ..Cursor::default()
    };
    agent.begin_recovery();
    // The first file is read to its end and put off as idle while the second
    // still has rows.
    for _ in 0..2 {
        let _ = agent.poll(true).await;
    }
    assert!(agent.run.cursor.recovering);
    // The listing no longer moves while real-time rows land in the first file.
    agent.run.sim.clock += 1_000;
    agent.run.sim.fault = Fault::Stale;
    agent.write(1, 1, true);
    for _ in 0..100 {
        let at = agent.run.events.len();
        let _ = agent.poll(true).await;
        assert!(agent.run.events[at..].iter().all(|e| e.recovered));
        if !agent.run.cursor.recovering {
            break;
        }
    }
    assert!(!agent.run.cursor.recovering, "recovery did not complete");
    assert_eq!(
        agent.delivered(),
        (0..7).collect::<Vec<u64>>(),
        "a row added during recovery was deferred or lost"
    );
}

#[tokio::test]
async fn recovery_marks_files_and_rows_added_during_the_pass_until_it_drains() {
    let mut agent = Agent::new(4);
    agent.roll(1, 100);
    agent.write(1, 5, true);
    agent.run.cursor = Cursor {
        server_names: vec!["SRV".into()],
        ..Cursor::default()
    };
    agent.begin_recovery();
    assert!(agent.poll(true).await.unwrap() > 0);
    assert!(agent.run.cursor.recovering);
    agent.roll(1, 200);
    agent.write(1, 4, true);
    for _ in 0..50 {
        let at = agent.run.events.len();
        let _ = agent.poll(true).await;
        assert!(agent.run.events[at..].iter().all(|e| e.recovered));
        if !agent.run.cursor.recovering {
            break;
        }
    }
    assert!(!agent.run.cursor.recovering, "recovery did not finish");
    assert_eq!(agent.delivered(), (0..9).collect::<Vec<u64>>());
    assert!(agent.run.events.iter().all(|e| e.recovered));
}

#[tokio::test]
async fn a_crash_mid_recovery_resumes_and_finishes_with_recovered_events() {
    let mut agent = Agent::new(2);
    agent.roll(1, 100);
    agent.write(1, 7, true);
    agent.roll(2, 200);
    agent.write(2, 6, true);
    agent.run.cursor = Cursor {
        sequence: 5,
        server_names: vec!["SRV".into()],
        ..Cursor::default()
    };
    agent.begin_recovery();
    let state = agent.state();
    agent.run.cursor.save(&state).unwrap();
    let _ = agent.poll(true).await;
    let _ = agent.poll(true).await;
    assert!(agent.run.cursor.recovering, "pass finished too early");
    let delivered_before = agent.run.events.len();
    assert!(delivered_before > 0 && delivered_before < 13);
    agent.run.cursor.save(&state).unwrap();

    // Restart: only the cursor file survives.
    agent.restart();
    assert!(agent.run.cursor.recovering, "recovery flag lost on restart");
    for _ in 0..100 {
        let at = agent.run.events.len();
        let _ = agent.poll(true).await;
        assert!(agent.run.events[at..].iter().all(|e| e.recovered));
        if !agent.run.cursor.recovering {
            break;
        }
    }
    assert!(!agent.run.cursor.recovering, "recovery did not finish");
    assert_eq!(agent.delivered(), (0..13).collect::<Vec<u64>>());
    assert!(agent.run.events.iter().all(|e| e.recovered));
    agent.run.cursor.save(&state).unwrap();
    assert!(!Cursor::load(&state).unwrap().recovering);
}

#[tokio::test]
async fn identical_rows_are_each_delivered_once() {
    for batch in [1, 2, 3, 50] {
        let mut agent = Agent::new(batch);
        agent.roll(1, 100);
        let file = audit_file(1, 100);
        let same = || row(7, 7);
        agent
            .run
            .sim
            .files
            .get_mut(&file)
            .unwrap()
            .push((3_584, vec![same(), same(), same()]));
        let _ = agent.poll(true).await;
        agent.restart();
        let blocks = agent.run.sim.files.get_mut(&file).unwrap();
        blocks[0].1.extend([same(), same()]);
        blocks.push((7_680, vec![same(), same()]));
        agent.drain().await;
        assert_eq!(agent.delivered(), [7; 7], "batch {batch}");
    }
}

#[tokio::test]
async fn a_cursor_of_0_1_42_takes_older_files_as_read_unless_still_written() {
    let mut agent = Agent::new(3);
    agent.roll(1, 100);
    agent.write(1, 4, true);
    agent.roll(1, 200);
    agent.roll(2, 150);
    agent.write(2, 2, true);
    agent.write(1, 6, true);
    // Delivered before the upgrade: everything up to id 7, in the newer file.
    let path = agent.run.state.path().join("c.cursor");
    std::fs::write(
        &path,
        format!(
            r#"{{"event_time":"2024-03-01T00:00:02.000000000","file_name":{},"offset":3584,"row_seq":1,"sequence":8}}"#,
            serde_json::to_string(&audit_file(1, 200)).unwrap()
        ),
    )
    .unwrap();
    agent.run.cursor = Cursor::load(&path).unwrap();
    agent.drain().await;
    // Ids 0..=3 are in an older closed file, 4 and 5 in an older file still
    // written and newer than the position, 6 to 8 are up to the position.
    let got = agent.delivered();
    assert!(!got.iter().any(|id| *id < 4), "{got:?}");
    assert_eq!(got, [9, 10, 11], "{got:?}");
}

#[tokio::test]
async fn a_status_that_names_no_file_finishes_none() {
    let mut agent = Agent::new(10);
    agent.roll(1, 100);
    agent.write(1, 4, true);
    agent.drain().await;
    // SQL Server answers but says nothing about the files being written.
    agent.run.sim.writing.clear();
    agent.drain().await;
    agent.write(1, 4, true);
    agent.drain().await;
    agent.check("no current file named");
}

const CRASHES: [Crash; 5] = [
    Crash::BeforeStaging,
    Crash::BeforeBuffering,
    Crash::Buffering,
    Crash::BeforeCommit,
    Crash::Committing,
];

/// Two audits with a closed file each and more rows than a page.
fn backlog(agent: &mut Agent) {
    agent.roll(1, 100);
    agent.write(1, 7, true);
    agent.roll(2, 150);
    agent.write(2, 7, true);
    agent.roll(1, 200);
    agent.write(1, 7, true);
}

#[tokio::test]
async fn a_crash_anywhere_neither_loses_nor_repeats_in_controld() {
    for crash in CRASHES {
        for before in 0..5 {
            let mut agent = Agent::new(3);
            backlog(&mut agent);
            for _ in 0..before {
                agent.step(Crash::No).await;
            }
            agent.step(crash).await;
            agent.settle_down().await;
            agent.check_stored(&format!("{crash:?} after {before}"));
        }
    }
}

#[tokio::test]
async fn rules_and_files_changing_across_a_crash_reuse_no_number() {
    for crash in CRASHES {
        for change in ["exclude", "delete", "grow", "degraded once"] {
            let mut agent = Agent::new(4);
            agent.roll(1, 100);
            agent.write(1, 4, true);
            // A row the driver cannot decode the first time only.
            let second = |agent: &mut Agent, poison: Vec<&'static str>| {
                agent.run.sim.files.get_mut(&audit_file(1, 100)).unwrap()[0].1[1].poison = poison;
            };
            if change == "degraded once" {
                second(&mut agent, vec!["object_name"]);
                for _ in 0..3 {
                    agent.step(Crash::BeforeStaging).await;
                }
            }
            agent.step(crash).await;
            // The rollover comes after, so the batch is the first file's.
            agent.roll(1, 200);
            agent.write(1, 12, true);
            // Before the restart reads again: the first row of the batch.
            match change {
                "exclude" => agent.run.sim.excluded = vec![0],
                // The whole first batch was that file's.
                "delete" if crash != Crash::BeforeStaging => {
                    agent.run.sim.files.remove(&audit_file(1, 100));
                }
                "grow" => agent.write(1, 3, false),
                "degraded once" => second(&mut agent, Vec::new()),
                _ => {}
            }
            agent.settle_down().await;
            // An excluded row that had not left is rightly not sent.
            if change == "exclude" && crash == Crash::BeforeStaging {
                agent.stored.insert(u64::MAX, 0);
            }
            // Readable at last, it no longer looks like the row already sent:
            // one row twice, none lost, no number for two rows.
            if change == "degraded once" {
                let twice = agent.stored.values().filter(|id| **id == 1).count();
                assert!((1..=2).contains(&twice), "{crash:?}: {twice}");
                if twice == 2 {
                    let number = *agent
                        .stored
                        .iter()
                        .rev()
                        .find(|(_, id)| **id == 1)
                        .unwrap()
                        .0;
                    agent.stored.remove(&number);
                }
            }
            agent.check_stored(&format!("{crash:?} {change}"));
        }
    }
}

#[tokio::test]
async fn random_crashes_with_rotation_neither_lose_nor_repeat() {
    for seed in 0..60 {
        let mut rng = Rng(seed);
        let mut agent = Agent::new(1 + usize::try_from(rng.below(8)).unwrap());
        let mut clock = 1_000;
        agent.roll(1, clock);
        agent.roll(2, clock + 1);
        for _ in 0..16 {
            for audit in [1, 2] {
                agent.write(audit, rng.below(7), rng.below(3) == 0);
            }
            if rng.below(3) == 0 {
                clock += 11;
                agent.roll(1 + rng.below(2), clock);
            }
            let crash = if rng.below(2) == 0 {
                CRASHES[usize::try_from(rng.below(5)).unwrap()]
            } else {
                Crash::No
            };
            // Also between a crash and the restart that sends the batch again.
            if rng.below(3) == 0 {
                agent.run.sim.rules = random_rules(&mut rng);
            }
            agent.step(crash).await;
        }
        agent.settle_down().await;
        agent.run.sim.rules.clear();
        agent.settle_down().await;
        agent.check_stored(&format!("seed {seed}"));
    }
}

#[tokio::test]
async fn many_files_are_taken_a_few_per_poll() {
    let mut agent = Agent::new(1_000);
    for time in 1..=300 {
        agent.roll(1, time);
        agent.write(1, 1, true);
    }
    let first = agent
        .tracker
        .poll(&mut agent.run.sim, &agent.run.cursor, 1_000, "i", &[])
        .await
        .unwrap();
    // One poll stays small and says there is more.
    assert!(first.full);
    assert!(agent.run.sim.asked <= 64 && agent.run.sim.reads <= 66);
    agent.drain().await;
    agent.check("three hundred files");
    let files = agent.run.cursor.files.as_ref().unwrap();
    let open = files.values().filter(|f| f.stage == Stage::Open).count();
    assert_eq!(open, 1);
}

/// One audit path of a source with several: the same loop as `Agent::step`.
struct SimPath(Arc<tokio::sync::Mutex<Agent>>);

impl PathReader for SimPath {
    async fn turn(&mut self) -> Result<Turn, SourceError> {
        let mut guard = self.0.lock().await;
        let state = guard.state();
        let agent = &mut *guard;
        if let Some(staged) = &agent.staged {
            return Ok(Turn::Events(staged.events.clone()));
        }
        let poll = agent
            .tracker
            .poll(
                &mut agent.run.sim,
                &agent.run.cursor,
                agent.run.batch,
                "i",
                &[],
            )
            .await;
        agent.run.sim.broken = false;
        let Ok(poll) = poll else {
            return Ok(Turn::Wait(Duration::from_secs(1)));
        };
        if poll.events.is_empty() {
            agent.run.cursor = poll.next;
            agent.run.cursor.save(&state)?;
            return Ok(if poll.full { Turn::Again } else { Turn::Idle });
        }
        let staged = Staged {
            next: poll.next,
            events: poll.events,
        };
        staged.stage(&state, &agent.run.cursor)?;
        let events = staged.events.clone();
        agent.staged = Some(staged);
        Ok(Turn::Events(events))
    }

    fn committed(&mut self) -> Result<(), SourceError> {
        let mut agent = self.0.try_lock().expect("no turn running");
        let state = agent.state();
        if let Some(staged) = agent.staged.take() {
            staged.commit(&state)?;
            agent.run.cursor = staged.next;
        }
        Ok(())
    }
}

struct Discovered(Arc<std::sync::Mutex<Vec<String>>>);

impl AuditDiscovery for Discovered {
    async fn discover(&mut self) -> Result<Vec<AuditEntry>, SourceError> {
        let paths = self.0.lock().unwrap().clone();
        Ok(paths
            .into_iter()
            .map(|path| AuditEntry {
                audit_name: path.clone(),
                path,
                enabled: true,
                file_audit: true,
            })
            .collect())
    }
}

#[tokio::test(start_paused = true)]
async fn several_paths_deliver_every_row_once_while_they_come_go_and_crash() {
    const PATHS: [&str; 3] = ["p0", "p1", "p2"];
    for seed in 0..12 {
        let mut rng = Rng(seed);
        let dir = tempfile::tempdir().unwrap();
        let agents: BTreeMap<String, Arc<tokio::sync::Mutex<Agent>>> = PATHS
            .iter()
            .zip(0..)
            .map(|(path, n)| {
                let mut agent = Agent::new(1 + usize::try_from(rng.below(6)).unwrap());
                agent.next_id = n * 100_000;
                agent.roll(1, 100);
                (
                    (*path).to_string(),
                    Arc::new(tokio::sync::Mutex::new(agent)),
                )
            })
            .collect();
        let named = Arc::new(std::sync::Mutex::new(PATHS.map(str::to_string).to_vec()));
        let open = || {
            let agents = agents.clone();
            MultiPathSource::with_readers(
                MultiPathConfig {
                    connection: SqlConnection::ConnectionString(Secret::new(
                        "Server=tcp:localhost,1433;User Id=sa;Password=x",
                    )),
                    paths: AuditPathSetting::Auto {
                        exclude: Vec::new(),
                    },
                    instance_id: "i".into(),
                    state_path: dir.path().join("m.cursor"),
                    poll_interval: Duration::from_secs(5),
                    batch_size: 10,
                    start_from: StartFrom::Now,
                    categories: Vec::new(),
                },
                Discovered(named.clone()),
                Box::new(move |cfg| {
                    let agent = agents[&cfg.audit_path].clone();
                    agent.try_lock().expect("closed").die();
                    Ok(SimPath(agent))
                }),
            )
            .unwrap()
        };
        let mut source = open();
        let mut stored: BTreeMap<u64, u64> = BTreeMap::new();
        let mut clock = 100;
        let mut buffer = |events: &[AuditEvent], take: usize| {
            for event in events.iter().take(take) {
                let raw: serde_json::Value = serde_json::from_str(&event.raw).unwrap();
                let id = raw["statement"].as_str().unwrap().parse().unwrap();
                stored.entry(event.sequence_no).or_insert(id);
            }
        };
        for _ in 0..25 {
            for agent in agents.values() {
                let mut agent = agent.lock().await;
                let rows = rng.below(6);
                agent.write(1, rows, rng.below(3) == 0);
                if rng.below(5) == 0 {
                    clock += 9;
                    agent.roll(1, clock);
                }
            }
            match rng.below(8) {
                // A folder leaves the discovery, or all come back.
                0 => {
                    let mut named = named.lock().unwrap();
                    if !named.is_empty() {
                        named.remove(0);
                    }
                }
                1 => *named.lock().unwrap() = PATHS.map(str::to_string).to_vec(),
                2 => tokio::time::advance(Duration::from_secs(6 * 60 * 60)).await,
                _ => {}
            }
            for _ in 0..rng.below(4) {
                let next = tokio::time::timeout(Duration::from_secs(30), source.next_batch());
                let Ok(events) = next.await else { break };
                let events = events.unwrap().unwrap();
                match rng.below(8) {
                    // Stopped before buffering, half way, or before committing.
                    0 => {
                        source = open();
                    }
                    1 => {
                        buffer(&events, events.len() / 2);
                        source = open();
                    }
                    2 => {
                        buffer(&events, events.len());
                        source = open();
                    }
                    _ => {
                        buffer(&events, events.len());
                        source.commit().unwrap();
                    }
                }
            }
        }
        *named.lock().unwrap() = PATHS.map(str::to_string).to_vec();
        tokio::time::advance(Duration::from_secs(6 * 60 * 60)).await;
        for _ in 0..2_000 {
            let next = tokio::time::timeout(Duration::from_secs(300), source.next_batch());
            let Ok(events) = next.await else { break };
            let events = events.unwrap().unwrap();
            buffer(&events, events.len());
            source.commit().unwrap();
        }
        let mut wanted = Vec::new();
        for agent in agents.values() {
            let agent = agent.lock().await;
            let first = agent.next_id / 100_000 * 100_000;
            wanted.extend(first..agent.next_id);
        }
        let mut got: Vec<u64> = stored.into_values().collect();
        got.sort_unstable();
        let missing = wanted.iter().filter(|id| !got.contains(id)).count();
        assert!(
            got == wanted,
            "seed {seed}: {} of {}, {missing} missing",
            got.len(),
            wanted.len()
        );
    }
}

#[tokio::test]
async fn one_failed_listing_keeps_every_file_position() {
    let mut agent = Agent::new(3);
    agent.roll(1, 100);
    agent.write(1, 10, true);
    agent.roll(1, 200);
    agent.write(1, 10, true);
    let _ = agent.poll(true).await;
    let _ = agent.poll(true).await;
    agent.run.sim.listable = false;
    let _ = agent.poll(true).await;
    agent.run.sim.listable = true;
    agent.drain().await;
    agent.check("one failed listing");
}

#[tokio::test]
async fn an_empty_file_is_not_finished_while_no_file_is_named() {
    let mut agent = Agent::new(100);
    agent.roll(1, 100);
    let named = std::mem::take(&mut agent.run.sim.writing);
    let _ = agent.poll(true).await;
    let _ = agent.poll(true).await;
    agent.run.sim.writing = named;
    agent.write(1, 5, true);
    agent.drain().await;
    agent.check("empty file, nothing named");
}

#[tokio::test]
async fn a_finished_file_named_again_is_read_again() {
    let mut agent = Agent::new(100);
    agent.roll(1, 100);
    agent.roll(2, 200);
    agent.write(1, 3, true);
    agent.write(2, 3, true);
    agent.drain().await;
    let named = agent.run.sim.writing.clone();
    agent.run.sim.writing = vec![audit_file(2, 200)];
    let _ = agent.poll(true).await;
    let _ = agent.poll(true).await;
    agent.run.sim.writing = named;
    agent.write(1, 5, true);
    agent.drain().await;
    agent.check("named again");
}

#[tokio::test]
async fn a_file_removed_before_it_was_looked_at_is_reported() {
    let mut agent = Agent::new(1_000);
    agent.roll(1, 1);
    agent.drain().await;
    for time in 2..=101 {
        agent.roll(1, time);
        agent.write(1, 1, true);
    }
    // One poll takes 64 of them; the rest go before they were identified.
    let _ = agent.poll(true).await;
    for time in 2..=100 {
        agent.run.sim.files.remove(&audit_file(1, time));
    }
    agent.drain().await;
    let lost = 101 - agent.delivered().len();
    assert!(
        lost > 0 && agent.warned.len() >= lost,
        "{lost} {}",
        agent.warned.len()
    );
}

#[tokio::test]
async fn a_hung_folder_does_not_hold_one_turn_for_every_file() {
    let mut agent = Agent::new(1_000);
    for time in 1..=60 {
        agent.roll(1, time);
        agent.write(1, 1, true);
    }
    agent.run.sim.slow_ms = 30_000;
    let before = agent.run.sim.clock;
    let _ = agent.poll(true).await;
    assert!(
        agent.run.sim.clock - before <= 90_000,
        "{}",
        agent.run.sim.clock - before
    );
    assert!(agent.full);
    agent.run.sim.slow_ms = 0;
    agent.drain().await;
    agent.check("after the folder answers again");
}

#[tokio::test]
async fn a_finished_file_that_grew_unseen_is_found_again() {
    // Nothing names it and the listing does not move: it is finished, and only
    // the look taken now and then can tell that it has more.
    let mut agent = Agent::new(100);
    agent.roll(1, 100);
    agent.roll(2, 200);
    agent.write(1, 3, true);
    agent.write(2, 3, true);
    agent.drain().await;
    agent.run.sim.writing = vec![audit_file(2, 200)];
    agent.drain().await;
    assert_eq!(
        agent.run.cursor.files.as_ref().unwrap()[&audit_file(1, 100)].stage,
        Stage::Finished
    );
    let _ = agent.poll(true).await;
    agent.run.sim.fault = Fault::Stale;
    agent.write(1, 4, true);
    agent.run.sim.clock += 61 * 60_000;
    agent.drain().await;
    agent.check("found by looking again");
}

#[tokio::test]
async fn wrong_answers_about_the_folder_never_lose_a_row() {
    const FAULTS: [Fault; 9] = [
        Fault::Failed,
        Fault::Unsupported,
        Fault::Empty,
        Fault::Partial,
        Fault::NoStatus,
        Fault::PartStatus,
        Fault::Late,
        Fault::Stale,
        Fault::None,
    ];
    for seed in 0..80 {
        let mut rng = Rng(seed);
        let mut agent = Agent::new(1 + usize::try_from(rng.below(8)).unwrap());
        let mut clock = 1_000;
        agent.run.sim.reserve = rng.below(2) == 0;
        agent.roll(1, clock);
        agent.roll(2, clock + 1);
        agent.step(Crash::No).await;
        // Rows of removed files that controld did not have then.
        let mut removed: Vec<(String, u64)> = Vec::new();
        let mut faulty = 0;
        for _ in 0..40 {
            for audit in [1, 2] {
                agent.write(audit, rng.below(5), rng.below(3) == 0);
            }
            if rng.below(4) == 0 {
                clock += 11;
                agent.roll(1 + rng.below(2), clock);
            }
            if rng.below(15) == 0 {
                agent.restart_sql();
            }
            if faulty == 0 {
                agent.run.sim.fault = if rng.below(3) == 0 {
                    faulty = 1 + rng.below(4);
                    FAULTS[usize::try_from(rng.below(9)).unwrap()]
                } else {
                    Fault::None
                };
            } else {
                faulty -= 1;
            }
            if rng.below(8) == 0 {
                // Rollover removes a closed file the agent knows of.
                let known = agent.run.cursor.files.clone().unwrap_or_default();
                let written: Vec<String> = agent.writing.values().cloned().collect();
                let closed: Vec<String> = agent
                    .run
                    .sim
                    .files
                    .keys()
                    .filter(|f| !written.contains(f) && known.contains_key(*f))
                    .cloned()
                    .collect();
                if !closed.is_empty() {
                    let file = &closed[usize::try_from(rng.below(closed.len() as u64)).unwrap()];
                    let had: Vec<u64> = agent.stored.values().copied().collect();
                    let rows = agent.run.sim.files.remove(file).unwrap();
                    removed.extend(
                        rows.iter()
                            .flat_map(|(_, rows)| rows)
                            .filter(|r| !had.contains(&r.id))
                            .map(|r| (file.clone(), r.id)),
                    );
                }
            }
            agent.run.sim.clock += 20_000;
            let crash = if rng.below(4) == 0 {
                CRASHES[usize::try_from(rng.below(5)).unwrap()]
            } else {
                Crash::No
            };
            agent.step(crash).await;
        }
        agent.run.sim.fault = Fault::None;
        agent.settle_down().await;
        let mut got: Vec<u64> = agent.stored.values().copied().collect();
        got.sort_unstable();
        let mut unique = got.clone();
        unique.dedup();
        assert_eq!(got.len(), unique.len(), "seed {seed}: a row stored twice");
        for id in (0..agent.next_id).filter(|id| !got.contains(id)) {
            let file = removed.iter().find(|(_, lost)| *lost == id).map(|(f, _)| f);
            let warned = file.is_some_and(|f| agent.warned.iter().any(|w| w.contains(f)));
            assert!(
                warned,
                "seed {seed}: row {id} lost without a warning ({file:?})"
            );
        }
    }
}

#[tokio::test]
async fn an_ignored_file_is_told_once() {
    let mut agent = Agent::new(10);
    agent.roll(1, 100);
    agent.write(1, 1, true);
    agent.write_foreign(&audit_file(7, 50), 2);
    let mut told = Vec::new();
    for _ in 0..6 {
        let poll = agent
            .tracker
            .poll(&mut agent.run.sim, &agent.run.cursor, 10, "i", &[])
            .await
            .unwrap();
        told.extend(poll.ignored);
        agent.run.cursor = poll.next;
        // Also when it is looked at again.
        agent.run.sim.clock += 61 * 60_000;
    }
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].contains("_50.sqlaudit") && told[0].contains("OTHER"),
        "{told:?}"
    );
}

#[tokio::test]
async fn a_file_truncated_when_closed_is_not_read_again() {
    let mut agent = Agent::new(7);
    agent.run.sim.reserve = true;
    agent.roll(1, 100);
    agent.write(1, 20, true);
    agent.drain().await;
    // Rollover: the closed file shrinks from its preallocated size.
    agent.roll(1, 200);
    agent.write(1, 20, true);
    agent.drain().await;
    // Audit off, then a restart with no file until the first record.
    agent.drop_audit(1);
    agent.drain().await;
    agent.roll(1, 300);
    agent.write(1, 3, true);
    agent.restart_sql();
    agent.drain().await;
    agent.clock_of_files = 400;
    agent.write(1, 3, true);
    agent.drain().await;
    agent.check("preallocated files");
}

/// Polls once a minute for `minutes`.
async fn poll_for(agent: &mut Agent, minutes: u64) {
    for _ in 0..minutes {
        agent.run.sim.clock += 60_000;
        let _ = agent.poll(true).await;
    }
}

#[tokio::test]
async fn a_finished_file_removed_after_a_look_again_warns_of_nothing() {
    let mut agent = Agent::new(100);
    agent.roll(1, 100);
    agent.write(1, 3, true);
    agent.write(1, 3, true);
    agent.drain().await;
    agent.roll(1, 200);
    agent.write(1, 3, true);
    agent.drain().await;
    let first = audit_file(1, 100);
    assert_eq!(
        agent.run.cursor.files.as_ref().unwrap()[&first].stage,
        Stage::Finished
    );
    agent.run.sim.clock += 61 * 60_000;
    let _ = agent.poll(true).await;
    agent.run.sim.files.remove(&first);
    agent.drain().await;
    agent.check("removed after being looked at again");
    assert!(agent.warned.is_empty(), "{:?}", agent.warned);
}

#[tokio::test]
async fn a_file_removed_while_it_is_being_closed_warns_of_nothing() {
    let mut agent = Agent::new(100);
    agent.roll(1, 100);
    agent.write(1, 3, true);
    agent.roll(1, 200);
    poll_for(&mut agent, 3).await;
    agent.run.sim.files.remove(&audit_file(1, 100));
    agent.drain().await;
    assert!(agent.warned.is_empty(), "{:?}", agent.warned);
}

#[tokio::test]
async fn ordinary_rotation_warns_of_nothing() {
    let mut rng = Rng(7);
    let mut agent = Agent::new(100);
    agent.run.sim.reserve = true;
    agent.roll(1, 1);
    for rotation in 2..=101_u64 {
        let minutes = 5 + rng.below(146);
        agent.write(1, 1 + rng.below(4), true);
        poll_for(&mut agent, minutes / 2).await;
        agent.write(1, rng.below(3), true);
        poll_for(&mut agent, minutes - minutes / 2).await;
        agent.roll(1, rotation);
        poll_for(&mut agent, 1 + rng.below(3)).await;
        if rotation > 10 {
            agent.run.sim.files.remove(&audit_file(1, rotation - 10));
        }
    }
    agent.drain().await;
    agent.check("rotation");
    assert!(agent.warned.is_empty(), "{:?}", agent.warned);
}

#[tokio::test]
async fn every_file_removed_with_rows_unread_is_warned_of() {
    let mut agent = Agent::new(100);
    agent.roll(1, 1);
    for rotation in 2..=21 {
        agent.write(1, 3, true);
        poll_for(&mut agent, 2).await;
        // More rows, a rollover and the removal, all between two polls.
        agent.write(1, 3, true);
        agent.roll(1, rotation);
        agent.run.sim.files.remove(&audit_file(1, rotation - 1));
        poll_for(&mut agent, 3).await;
        let file = audit_file(1, rotation - 1);
        assert!(
            agent.warned.iter().any(|w| w.contains(&file)),
            "{rotation}: {:?}",
            agent.warned
        );
    }
    assert_eq!(agent.warned.len(), 20);
}

#[tokio::test]
async fn a_file_that_times_out_holds_back_no_other() {
    let mut agent = Agent::new(100);
    agent.roll(1, 100);
    agent.roll(2, 200);
    // Another audit's closed file, first by name, never answers.
    agent.write_foreign(&audit_file(0, 50), 1);
    agent.run.sim.hung = Some(audit_file(0, 50));
    agent.run.sim.slow_ms = 0;
    agent.write(1, 2, true);
    agent.write(2, 3, true);
    poll_for(&mut agent, 50).await;
    agent.check("behind a file that times out");
    // It is asked less and less often.
    assert!(agent.run.sim.asked <= 8, "{}", agent.run.sim.asked);
}

#[tokio::test]
async fn quiet_files_nobody_names_are_asked_ever_less_often() {
    let mut agent = Agent::new(100);
    for audit in 1..=16 {
        agent.roll(audit, 100 + audit);
        agent.write(audit, 2, true);
    }
    agent.drain().await;
    // SQL Server restarted and no record arrived: no file is named.
    agent.restart_sql();
    poll_for(&mut agent, 10).await;
    let before = agent.run.sim.looked;
    for _ in 0..120 {
        agent.run.sim.clock += 5_000;
        let _ = agent.poll(true).await;
    }
    let asked = agent.run.sim.looked - before;
    assert!(asked <= 16 * 4, "{asked} queries in ten minutes");
    // The file written next is read at the next poll, however long the wait.
    agent.write(3, 2, true);
    agent.run.sim.clock += 5_000;
    let _ = agent.poll(true).await;
    let _ = agent.poll(true).await;
    agent.check("written after a quiet spell");
}

#[tokio::test]
async fn unchanged_named_files_are_not_asked_every_poll() {
    let mut agent = Agent::new(100);
    for audit in 1..=16 {
        agent.roll(audit, 100 + audit);
        agent.write(audit, 4, true);
    }
    agent.drain().await;
    agent.check("16 named files");
    assert_eq!(agent.run.sim.writing.len(), 16, "all files are named");
    let files = agent.run.cursor.files.as_ref().unwrap();
    assert_eq!(files.len(), 16);
    assert!(files.values().all(|f| f.stage == Stage::Open), "{files:?}");
    // The agent restarts: the in-memory quiet and idle state is gone while
    // SQL Server still names the same 16 open files.
    agent.restart();
    agent.run.sim.clock += 5_000;
    assert_eq!(agent.poll(true).await, Ok(0));
    let before = (
        agent.run.sim.listed,
        agent.run.sim.looked,
        agent.run.sim.reads,
    );
    // Ten minutes at the default five-second poll interval, nothing changes.
    for _ in 0..120 {
        agent.run.sim.clock += 5_000;
        assert_eq!(agent.poll(true).await, Ok(0));
    }
    let listed = agent.run.sim.listed - before.0;
    let newest = agent.run.sim.looked - before.1;
    let reads = agent.run.sim.reads - before.2;
    assert_eq!(listed, 120, "one listing each poll");
    assert!(
        newest <= 16 * 9,
        "newest {newest} (listed {listed}, reads {reads}) over ten minutes"
    );
    assert!(
        reads <= 16 * 4,
        "reads {reads} (listed {listed}, newest {newest}) over ten minutes"
    );
    // Rows appended afterwards are read at the next polls.
    agent.write(3, 2, true);
    agent.run.sim.clock += 5_000;
    let _ = agent.poll(true).await;
    let _ = agent.poll(true).await;
    agent.check("rows appended after the quiet ten minutes");
}

#[tokio::test]
async fn a_named_file_that_grows_with_a_stale_listing_is_found_within_four_minutes() {
    let mut agent = Agent::new(100);
    agent.roll(1, 100);
    agent.write(1, 3, true);
    agent.drain().await;
    // SQL Server keeps naming the file and its listing never moves.
    agent.run.sim.fault = Fault::Stale;
    agent.write(1, 2, true);
    poll_for(&mut agent, 5).await;
    agent.check("named file grown with a stale listing");
}

fn warned_of(agent: &Agent, file: &str) -> bool {
    agent.warned.iter().any(|w| w.contains(file))
}

#[tokio::test]
async fn a_file_deleted_between_the_listing_and_its_first_read_is_warned_of() {
    let mut agent = Agent::new(100);
    agent.roll(1, 100);
    agent.write(1, 3, true);
    agent.roll(1, 200);
    agent.run.sim.vanish = Some(audit_file(1, 100));
    agent.drain().await;
    assert!(warned_of(&agent, &audit_file(1, 100)), "{:?}", agent.warned);
}

#[tokio::test]
async fn a_file_deleted_when_partly_read_is_warned_of() {
    let mut agent = Agent::new(2);
    agent.roll(1, 100);
    agent.write(1, 9, true);
    agent.roll(1, 200);
    let _ = agent.poll(true).await;
    assert_eq!(agent.delivered().len(), 2);
    agent.run.sim.vanish = Some(audit_file(1, 100));
    agent.drain().await;
    assert!(warned_of(&agent, &audit_file(1, 100)), "{:?}", agent.warned);
}

#[tokio::test]
async fn a_file_with_nothing_read_that_can_hold_records_is_warned_of() {
    let mut agent = Agent::new(100);
    // Preallocated: its size says nothing about what it holds.
    agent.run.sim.reserve = true;
    agent.roll(1, 100);
    agent.roll(1, 200);
    agent.drain().await;
    // Records within the second of the last write, then the removal.
    let file = audit_file(1, 100);
    let blocks = agent.run.sim.files.get_mut(&file).unwrap();
    blocks.push((3_584, vec![row(0, 1)]));
    agent.run.sim.files.remove(&file);
    agent.drain().await;
    assert!(warned_of(&agent, &file), "{:?}", agent.warned);
}

const TOO_COMPLEX: &str = "query: Token error: 'An expression services limit has been reached.' \
    on server X executing  on line 1 (code: 8632, state: 8, class: 17)";

/// Rule `i` excludes user `u{i % 3}` on object `o{i % 5}`.
fn some_rules(n: u64) -> Vec<ExclusionRule> {
    (0..n)
        .map(|i| {
            let condition = |field: &str, pattern: String| ExclusionCondition {
                field: field.into(),
                pattern,
            };
            ExclusionRule {
                id: i.to_string(),
                field: String::new(),
                pattern: String::new(),
                conditions: vec![
                    condition("principal", format!("u{}", i % 3)),
                    condition("object", format!("o{}", i % 5)),
                ],
            }
        })
        .collect()
}

/// Appends `rows` rows, polls until quiet and returns the ids delivered from them.
async fn read_more(run: &mut Run, rows: u64) -> Vec<u64> {
    let from = run
        .sim
        .files
        .values()
        .flatten()
        .map(|b| b.1.len() as u64)
        .sum::<u64>();
    let before = run.events.len();
    for id in from..from + rows {
        run.append(1, id % 7 == 0, row(id, id));
    }
    run.drain().await;
    run.events[before..]
        .iter()
        .map(|e| {
            let raw: serde_json::Value = serde_json::from_str(&e.raw).unwrap();
            raw["statement"].as_str().unwrap().parse().unwrap()
        })
        .collect()
}

/// The ids of `from..to` that none of `rules` excludes.
fn kept_by(rules: &[ExclusionRule], from: u64, to: u64) -> Vec<u64> {
    (from..to)
        .filter(|id| !Sim::hides(rules, &row(*id, *id)))
        .collect()
}

#[tokio::test]
async fn rules_sql_server_rejects_never_stop_the_reading() {
    let mut run = Run::new(4);
    run.sim.rules = some_rules(6);
    run.sim.capacity = Some((4, TOO_COMPLEX));
    // Half the rules, then one: that one still hides its events, no other does.
    let got = read_more(&mut run, 60).await;
    assert_eq!(got, kept_by(&some_rules(1), 0, 60));
    assert_eq!(run.sim.rejected, 2);
    let said = run.sim.fit.degraded().unwrap();
    assert!(
        said.contains("error 8632") && said.contains("1 of 6"),
        "{said}"
    );
    assert!(said.contains("10 minutes"), "{said}");
    // Remembered: no query is rejected again.
    assert_eq!(
        read_more(&mut run, 30).await,
        kept_by(&some_rules(1), 60, 90)
    );
    assert_eq!(run.sim.rejected, 2);
    // Rules that fit are applied whole again.
    run.sim.rules = some_rules(2);
    assert_eq!(
        read_more(&mut run, 30).await,
        kept_by(&some_rules(2), 90, 120)
    );
    assert_eq!(run.sim.rejected, 2);
    assert_eq!(run.sim.fit.degraded(), None);
    run.check("rules too big, then small");
}

async fn read_one_rule_fit(fit: &mut RuleFit, sim: &mut Sim, rules: &[ExclusionRule]) {
    let at = Cursor::default();
    let mut page = SimPage {
        sim,
        at: &at,
        skip: 0,
        take: 1,
        column: None,
    };
    read_fitting(fit, &mut page, rules, true)
        .await
        .expect("a read");
}

#[tokio::test(start_paused = true)]
async fn degraded_rules_retry_full_backoff_doubles_and_success_resets() {
    let rules = some_rules(6);
    let mut sim = Sim {
        capacity: Some((4, TOO_COMPLEX)),
        ..Sim::default()
    };
    let mut fit = RuleFit::default();
    read_one_rule_fit(&mut fit, &mut sim, &rules).await;
    assert_eq!(sim.rejected, 2);
    let said = fit.degraded().unwrap();
    assert!(
        said.contains("1 of 6") && said.contains("error 8632"),
        "{said}"
    );
    assert!(said.contains("10 minutes"), "{said}");

    // Not due yet: the reduced set is used and nothing is rejected.
    tokio::time::advance(Duration::from_secs(599)).await;
    read_one_rule_fit(&mut fit, &mut sim, &rules).await;
    assert_eq!(sim.rejected, 2);
    assert!(fit.degraded().unwrap().contains("1 second"));

    // First retry at ten minutes tries all rules, fails and doubles to twenty.
    tokio::time::advance(Duration::from_secs(1)).await;
    read_one_rule_fit(&mut fit, &mut sim, &rules).await;
    assert_eq!(sim.rejected, 4);
    let said = fit.degraded().unwrap();
    assert!(said.contains("20 minutes"), "{said}");

    // Doubling: 20 -> 40 -> 60 -> 60 (maximum).
    tokio::time::advance(Duration::from_secs(20 * 60)).await;
    read_one_rule_fit(&mut fit, &mut sim, &rules).await;
    assert_eq!(sim.rejected, 6);
    assert!(fit.degraded().unwrap().contains("40 minutes"));

    tokio::time::advance(Duration::from_secs(40 * 60)).await;
    read_one_rule_fit(&mut fit, &mut sim, &rules).await;
    assert_eq!(sim.rejected, 8);
    assert!(fit.degraded().unwrap().contains("60 minutes"));

    tokio::time::advance(Duration::from_secs(60 * 60)).await;
    read_one_rule_fit(&mut fit, &mut sim, &rules).await;
    assert_eq!(sim.rejected, 10);
    assert!(fit.degraded().unwrap().contains("60 minutes"));

    // A successful full retry clears the degraded state and resets the backoff.
    sim.capacity = Some((12, TOO_COMPLEX));
    tokio::time::advance(Duration::from_secs(60 * 60)).await;
    read_one_rule_fit(&mut fit, &mut sim, &rules).await;
    assert_eq!(sim.rejected, 10);
    assert_eq!(fit.degraded(), None);

    sim.capacity = Some((4, TOO_COMPLEX));
    read_one_rule_fit(&mut fit, &mut sim, &rules).await;
    assert_eq!(sim.rejected, 12);
    assert!(fit.degraded().unwrap().contains("10 minutes"));
}

#[tokio::test(start_paused = true)]
async fn a_rule_change_retries_the_full_set_at_once_and_restarts_the_backoff() {
    let rules = some_rules(6);
    let mut sim = Sim {
        capacity: Some((4, TOO_COMPLEX)),
        ..Sim::default()
    };
    let mut fit = RuleFit::default();
    read_one_rule_fit(&mut fit, &mut sim, &rules).await;
    assert_eq!(sim.rejected, 2);
    tokio::time::advance(Duration::from_secs(60)).await;
    // Not due for another nine minutes, but the rules changed.
    let changed = some_rules(5);
    read_one_rule_fit(&mut fit, &mut sim, &changed).await;
    assert_eq!(sim.rejected, 3);
    let said = fit.degraded().unwrap();
    assert!(
        said.contains("2 of 5") && said.contains("10 minutes"),
        "{said}"
    );
}

#[tokio::test]
async fn rules_dropped_in_the_middle_of_a_page_read_it_again() {
    let rules = some_rules(2);
    let mut sim = Sim {
        capacity: Some((0, TOO_COMPLEX)),
        ..Sim::default()
    };
    let at = Cursor::default();
    let mut fit = RuleFit::default();
    let mut page = SimPage {
        sim: &mut sim,
        at: &at,
        skip: 3,
        take: 1,
        column: None,
    };
    assert!(read_fitting(&mut fit, &mut page, &rules, false)
        .await
        .is_err());
    assert!(read_fitting(&mut fit, &mut page, &rules, false)
        .await
        .is_ok());
    assert_eq!(sim.rejected, 2);
}

#[tokio::test]
async fn in_the_last_resort_every_event_is_delivered() {
    let mut run = Run::new(4);
    run.sim.rules = some_rules(5);
    run.sim.capacity = Some((0, TOO_COMPLEX));
    assert_eq!(read_more(&mut run, 40).await, (0..40).collect::<Vec<_>>());
    assert_eq!(run.sim.rejected, 3);
}

#[tokio::test]
async fn a_timeout_drops_the_rules_only_when_the_page_works_without_them() {
    let mut run = Run::new(4);
    run.sim.rules = some_rules(8);
    // It times out whatever the rules: they are not to blame.
    run.sim.failing = Some("query timed out");
    run.append(1, true, row(0, 0));
    assert!(run.poll(true).await.is_err());
    run.sim.failing = None;
    run.sim.capacity = Some((16, "query timed out"));
    assert_eq!(
        read_more(&mut run, 20).await,
        kept_by(&some_rules(8), 1, 21)
    );
    // Only with the rules: without any, at once.
    run.sim.capacity = Some((4, "query timed out"));
    run.sim.rules = some_rules(9);
    // What was excluded in the block still open comes too.
    let mut got = read_more(&mut run, 20).await;
    got.retain(|id| *id >= 21);
    assert_eq!(got, (21..41).collect::<Vec<_>>());
    assert_eq!(run.sim.rejected, 1);
    run.check("after a timeout");
}

#[tokio::test]
async fn an_error_that_is_not_about_the_rules_drops_none() {
    let mut run = Run::new(4);
    run.sim.rules = some_rules(3);
    run.sim.capacity = Some((0, "query: permission denied (code: 297, state: 1)"));
    run.append(1, true, row(0, 0));
    for _ in 0..3 {
        assert!(run.poll(true).await.is_err());
    }
    run.sim.capacity = None;
    assert_eq!(
        read_more(&mut run, 20).await,
        kept_by(&some_rules(3), 1, 21)
    );
}
