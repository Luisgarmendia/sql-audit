//! Several paths taking turns, on a paused clock.

use super::*;
use crate::sqlserver::Secret;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Script {
    /// Batches still to read, by row number.
    batches: VecDeque<u64>,
    /// The batch read and not yet committed.
    out: Option<u64>,
    failing: bool,
    /// How long a turn takes.
    slow: Duration,
    turns: usize,
}

type World = Arc<Mutex<BTreeMap<String, Script>>>;

struct Reader {
    path: String,
    world: World,
}

impl PathReader for Reader {
    async fn turn(&mut self) -> Result<Turn, SourceError> {
        let slow = {
            let mut world = self.world.lock().unwrap();
            let script = world.entry(self.path.clone()).or_default();
            script.turns += 1;
            script.slow
        };
        tokio::time::sleep(slow).await;
        let mut world = self.world.lock().unwrap();
        let script = world.get_mut(&self.path).unwrap();
        if script.failing {
            return Ok(Turn::Wait(Duration::from_secs(60)));
        }
        let Some(row) = script.out.or_else(|| script.batches.pop_front()) else {
            return Ok(Turn::Idle);
        };
        script.out = Some(row);
        Ok(Turn::Events(vec![AuditEvent {
            instance_id: "i".into(),
            sequence_no: row,
            statement: Some(self.path.clone()),
            ..Default::default()
        }]))
    }

    fn committed(&mut self) -> Result<(), SourceError> {
        self.world.lock().unwrap().get_mut(&self.path).unwrap().out = None;
        Ok(())
    }
}

/// Answers with the folders the test currently has.
struct Folders(Arc<Mutex<Vec<String>>>);

impl AuditDiscovery for Folders {
    async fn discover(&mut self) -> Result<Vec<AuditEntry>, SourceError> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .iter()
            .map(|path| AuditEntry {
                audit_name: path.clone(),
                path: path.clone(),
                enabled: true,
                file_audit: true,
            })
            .collect())
    }
}

struct Bed {
    dir: tempfile::TempDir,
    world: World,
    folders: Arc<Mutex<Vec<String>>>,
}

impl Bed {
    fn new(folders: &[&str]) -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            world: World::default(),
            folders: Arc::new(Mutex::new(folders.iter().map(|f| (*f).into()).collect())),
        }
    }

    fn write(&self, path: &str, rows: std::ops::Range<u64>) {
        let mut world = self.world.lock().unwrap();
        world.entry(path.into()).or_default().batches.extend(rows);
    }

    fn turns(&self, path: &str) -> usize {
        self.world.lock().unwrap().get(path).map_or(0, |s| s.turns)
    }

    fn config(&self) -> MultiPathConfig {
        MultiPathConfig {
            connection: SqlConnection::ConnectionString(Secret::new(
                "Server=tcp:localhost,1433;User Id=sa;Password=x",
            )),
            paths: AuditPathSetting::Auto {
                exclude: Vec::new(),
            },
            instance_id: "i".into(),
            state_path: self.dir.path().join("b.cursor"),
            poll_interval: Duration::from_secs(5),
            batch_size: 10,
            start_from: StartFrom::Now,
            categories: Vec::new(),
        }
    }

    fn source(&self) -> MultiPathSource<Folders, Reader> {
        let world = self.world.clone();
        MultiPathSource::with_readers(
            self.config(),
            Folders(self.folders.clone()),
            Box::new(move |cfg| {
                Ok(Reader {
                    path: cfg.audit_path,
                    world: world.clone(),
                })
            }),
        )
        .unwrap()
    }
}

/// The path and row of the next batch, committed; `None` within `limit`.
async fn next(source: &mut MultiPathSource<Folders, Reader>, limit: u64) -> Option<(String, u64)> {
    let batch = tokio::time::timeout(Duration::from_secs(limit), source.next_batch());
    let events = batch.await.ok()?.unwrap().unwrap();
    source.commit().unwrap();
    let local = events[0].sequence_no & ((1 << NAMESPACE_SHIFT) - 1);
    Some((events[0].statement.clone().unwrap(), local))
}

async fn drain(source: &mut MultiPathSource<Folders, Reader>, limit: u64) -> Vec<(String, u64)> {
    let mut all = Vec::new();
    while let Some(row) = next(source, limit).await {
        all.push(row);
        assert!(all.len() < 1_000, "does not stop");
    }
    all
}

#[tokio::test(start_paused = true)]
async fn an_idle_path_does_not_hold_back_a_busy_one() {
    let bed = Bed::new(&["a", "b"]);
    let mut source = bed.source();
    bed.write("b", 0..20);
    assert_eq!(drain(&mut source, 60).await.len(), 20);
    // Idle paths are asked once per poll interval, not at every turn.
    assert!(bed.turns("a") <= 15, "{}", bed.turns("a"));
}

#[tokio::test(start_paused = true)]
async fn a_failing_or_slow_path_does_not_hold_back_the_others() {
    let bed = Bed::new(&["a", "b", "c"]);
    bed.world
        .lock()
        .unwrap()
        .entry("a".into())
        .or_default()
        .failing = true;
    bed.world
        .lock()
        .unwrap()
        .entry("c".into())
        .or_default()
        .slow = Duration::from_secs(20);
    let mut source = bed.source();
    bed.write("b", 0..6);
    let got = drain(&mut source, 120).await;
    assert_eq!(got.len(), 6);
    assert!(bed.turns("a") <= 3 + 120 / 60);
}

#[tokio::test(start_paused = true)]
async fn busy_paths_take_turns() {
    let bed = Bed::new(&["a", "b"]);
    bed.write("a", 0..50);
    bed.write("b", 0..3);
    let mut source = bed.source();
    let mut paths = Vec::new();
    for _ in 0..6 {
        paths.push(next(&mut source, 60).await.unwrap().0);
    }
    assert_eq!(paths, ["a", "b", "a", "b", "a", "b"]);
}

#[tokio::test(start_paused = true)]
async fn a_folder_moved_while_the_old_one_is_idle_is_discovered() {
    let bed = Bed::new(&["old"]);
    let mut source = bed.source();
    bed.write("old", 0..2);
    assert_eq!(drain(&mut source, 60).await.len(), 2);
    *bed.folders.lock().unwrap() = vec!["new".into()];
    bed.write("new", 0..2);
    // Within the rediscovery interval of five minutes.
    let soon = 5 * 60 + 10;
    assert_eq!(next(&mut source, soon).await, Some(("new".into(), 0)));
    assert_eq!(next(&mut source, soon).await, Some(("new".into(), 1)));
}

#[tokio::test(start_paused = true)]
async fn a_removed_path_is_read_to_its_end_also_after_a_restart_and_resumes() {
    let bed = Bed::new(&["a", "b"]);
    let mut source = bed.source();
    bed.write("a", 0..5);
    assert_eq!(next(&mut source, 60).await, Some(("a".into(), 0)));
    // Discovery stops naming it with rows unread, and the process restarts.
    *bed.folders.lock().unwrap() = vec!["b".into()];
    drop(source);
    let mut source = bed.source();
    let got = drain(&mut source, 60).await;
    assert_eq!(got.iter().map(|r| r.1).collect::<Vec<_>>(), [1, 2, 3, 4]);
    // One discovery without it may be a short answer; two close it.
    assert!(source.sources.contains_key("a"));
    assert!(next(&mut source, 5 * 60 + 10).await.is_none());
    assert!(!source.sources.contains_key("a"), "read to its end");
    // Back again: it continues with what is new, under the same numbers.
    *bed.folders.lock().unwrap() = vec!["a".into(), "b".into()];
    bed.write("a", 5..6);
    assert_eq!(next(&mut source, 7 * 60 * 60).await, Some(("a".into(), 5)));
}

#[tokio::test(start_paused = true)]
async fn a_batch_out_on_one_path_waits_while_another_is_read() {
    let bed = Bed::new(&["a", "b"]);
    bed.write("a", 0..1);
    bed.write("b", 0..2);
    let mut source = bed.source();
    // Returned and never committed: the process stops.
    let first = source.next_batch().await.unwrap().unwrap();
    assert_eq!(first[0].statement.as_deref(), Some("a"));
    drop(source);
    let mut source = bed.source();
    let got = drain(&mut source, 60).await;
    assert_eq!(got.len(), 3, "{got:?}");
}

#[tokio::test(start_paused = true)]
async fn a_dropped_next_batch_loses_nothing() {
    let bed = Bed::new(&["a", "b"]);
    bed.world
        .lock()
        .unwrap()
        .entry("a".into())
        .or_default()
        .slow = Duration::from_secs(10);
    bed.write("a", 0..3);
    bed.write("b", 0..3);
    let mut source = bed.source();
    let mut got = Vec::new();
    // Dropped while a turn runs and while it sleeps, again and again.
    for _ in 0..60 {
        got.extend(next(&mut source, 7).await);
        got.extend(next(&mut source, 11).await);
    }
    got.sort();
    assert_eq!(got.len(), 6, "{got:?}");
}

#[tokio::test(start_paused = true)]
async fn a_path_that_cannot_be_opened_is_in_the_health_with_its_reason() {
    let bed = Bed::new(&["good", "broken"]);
    let health = SharedPollHealth::default();
    let world = bed.world.clone();
    let mut source = MultiPathSource::with_readers(
        bed.config(),
        Folders(bed.folders.clone()),
        Box::new(move |cfg| {
            if cfg.audit_path == "broken" {
                return Err(SourceError::Read("corrupt cursor file".into()));
            }
            Ok(Reader {
                path: cfg.audit_path,
                world: world.clone(),
            })
        }),
    )
    .unwrap()
    .with_health(health.clone());
    bed.write("good", 0..1);
    assert!(next(&mut source, 60).await.is_some());
    let seen = health.snapshot();
    let (_, message) = seen["broken"].error.clone().expect("an error");
    assert!(message.contains("corrupt cursor file"), "{message}");
    assert!(seen["good"].error.is_none());
}
