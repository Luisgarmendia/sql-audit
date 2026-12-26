//! Persisted read position of the SQL Server source (S8: restarts never re-emit or skip).

use crate::pb::AuditEvent;
use crate::source::SourceError;
use chrono::NaiveDateTime;
use prost::Message;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const TIME_FORMAT: &str = "%Y-%m-%dT%H:%M:%S%.9f";

/// Position of the last emitted row: (event_time, file_name, audit_file_offset,
/// sequence_number), plus the per-instance sequence counter derived alongside it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cursor {
    /// The last row delivered.
    pub last: Option<Position>,
    pub sequence: u64,
    /// A safe recovery pass (`<cursor>.recover`) is re-reading existing files.
    /// Persisted until every existing audit file has been drained once.
    pub recovering: bool,
    /// The block passed to `fn_get_audit_file`: it and everything before it was
    /// delivered. `None` reads every file.
    pub resume: Option<Block>,
    /// Fingerprints of the rows after `resume` already delivered.
    pub done: Vec<u64>,
    /// Rows up to this position belong to before this cursor: where it started,
    /// or where an older agent's cursor left off.
    pub floor: Option<Position>,
    /// The position of each file of the folder; `None` while the whole pattern
    /// is read with the position above.
    pub files: Option<BTreeMap<String, FileState>>,
    /// Every name this instance has been seen with: a renamed server still owns
    /// the files it wrote before.
    pub server_names: Vec<String>,
}

/// What is known of one audit file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    /// Not yet known to be of this instance.
    #[default]
    Unidentified,
    /// It had no record when first seen.
    Empty,
    Open,
    /// Read to its end once while no audit wrote it.
    Closing,
    Finished,
    /// Of another instance.
    Ignored,
}

/// The position within one file, as in [`Cursor`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileState {
    #[serde(default)]
    pub stage: Stage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<Block>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub done: Vec<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "stored_position"
    )]
    pub floor: Option<Position>,
    /// What the listing last said of the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facts: Option<Facts>,
    /// When its stage was last checked, Unix milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<i64>,
    /// Since when the listings do not show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing: Option<i64>,
    /// A read found nothing new while no audit was said to write it; the next
    /// listing has to bear that out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ended: bool,
    /// It was read to its end, and nothing since says it grew: removing it loses
    /// nothing. Only decides that warning.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read: bool,
    /// Its absence was already reported.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub warned: bool,
    /// It was already said to be another server's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub told: bool,
}

impl FileState {
    /// Whether something of the file was read, so that reading it again only
    /// reads what follows.
    pub(crate) fn has_position(&self) -> bool {
        self.resume.is_some() || !self.done.is_empty()
    }
}

/// What a folder listing says of a file. Any of it can be stale while SQL
/// Server holds the file, so a difference only ever makes the agent look again.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Facts {
    pub size: i64,
    pub created: String,
    pub written: String,
}

/// A position as `(event_time, file, offset, row_seq)`.
mod stored_position {
    use super::{Position, TIME_FORMAT};
    use chrono::NaiveDateTime;
    use serde::{de::Error, Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(p: &Option<Position>, s: S) -> Result<S::Ok, S::Error> {
        p.as_ref()
            .map(|p| {
                (
                    p.event_time.format(TIME_FORMAT).to_string(),
                    &p.file_name,
                    p.offset,
                    p.row_seq,
                )
            })
            .serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Position>, D::Error> {
        Option::<(String, String, i64, i64)>::deserialize(d)?
            .map(|(time, file_name, offset, row_seq)| {
                Ok(Position {
                    event_time: NaiveDateTime::parse_from_str(&time, TIME_FORMAT)
                        .map_err(D::Error::custom)?,
                    file_name,
                    offset,
                    row_seq,
                })
            })
            .transpose()
    }
}

/// A block of an audit file: the records that share one offset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub file: String,
    pub offset: i64,
}

/// What orders the files of an audit: the creation time that ends their name.
pub(crate) fn file_key(name: &str) -> i64 {
    name.strip_suffix(".sqlaudit")
        .and_then(|stem| stem.rsplit('_').next())
        .and_then(|digits| digits.parse().ok())
        .unwrap_or(0)
}

/// Where a source with no cursor file yet starts reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartFrom {
    /// Skip existing history: start after the newest audit record.
    Now,
    /// Read every existing record.
    Beginning,
}

/// The first cursor of a source with no state file. `newest` is the position of the
/// newest existing record, if any; `Now` starts after it, `Beginning` before everything.
pub fn initial_cursor(start_from: StartFrom, newest: Option<Position>) -> Cursor {
    match start_from {
        StartFrom::Now => Cursor {
            floor: newest.clone(),
            last: newest,
            ..Cursor::default()
        },
        StartFrom::Beginning => Cursor::default(),
    }
}

/// Ordering key of an audit row. The derived order (field order) is the SQL
/// `ORDER BY`: one audit record can span many rows sharing time, file and offset
/// (e.g. a batch of 167 statements), told apart only by `sequence_number`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub event_time: NaiveDateTime,
    pub file_name: String,
    pub offset: i64,
    pub row_seq: i64,
}

/// `row_seq` of cursor files written before it existed: everything at that offset was
/// already consumed, so a restart never re-emits it.
fn legacy_row_seq() -> i64 {
    i64::MAX
}

#[derive(Serialize, Deserialize)]
struct Stored {
    event_time: Option<String>,
    file_name: String,
    offset: i64,
    #[serde(default = "legacy_row_seq")]
    row_seq: i64,
    sequence: u64,
    /// Present only from agents that support the safe recovery marker.
    #[serde(default)]
    recovering: bool,
    /// Absent in the files of older agents.
    #[serde(default)]
    version: u32,
    #[serde(default)]
    resume: Option<Block>,
    #[serde(default)]
    done: Vec<u64>,
    #[serde(default)]
    floor: Option<(String, String, i64, i64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    files: Option<BTreeMap<String, FileState>>,
    #[serde(default)]
    server_names: Vec<String>,
}

/// Written from this version of the cursor file on.
const VERSION: u32 = 2;

fn time_of(text: &str) -> Result<NaiveDateTime, SourceError> {
    NaiveDateTime::parse_from_str(text, TIME_FORMAT)
        .map_err(|e| SourceError::Read(format!("corrupt cursor time: {e}")))
}

impl Cursor {
    /// `<event_time>/<file>/<offset>` for logs, or `none` before the first row.
    pub fn describe(&self) -> String {
        match &self.last {
            Some(p) => format!(
                "{}/{}/{}",
                p.event_time.format(TIME_FORMAT),
                p.file_name,
                p.offset
            ),
            None => "none".into(),
        }
    }

    /// Loads the cursor; a missing file is a fresh cursor, a corrupt one is an error
    /// (resetting silently would re-emit history).
    pub fn load(path: &Path) -> Result<Self, SourceError> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(SourceError::Read(format!("reading cursor file: {e}"))),
        };
        Self::from_bytes(text.as_bytes())
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, SourceError> {
        let stored: Stored = serde_json::from_slice(bytes)
            .map_err(|e| SourceError::Read(format!("corrupt cursor file: {e}")))?;
        let last = match stored.event_time {
            Some(t) => Some(Position {
                event_time: time_of(&t)?,
                file_name: stored.file_name,
                offset: stored.offset,
                row_seq: stored.row_seq,
            }),
            None => None,
        };
        // An older agent may have left the block of its last row half read, so
        // none is taken as delivered: it reads every file, from its position on.
        let floor = if stored.version < VERSION {
            last.clone()
        } else {
            match stored.floor {
                Some((time, file_name, offset, row_seq)) => Some(Position {
                    event_time: time_of(&time)?,
                    file_name,
                    offset,
                    row_seq,
                }),
                None => None,
            }
        };
        Ok(Self {
            last,
            sequence: stored.sequence,
            recovering: stored.recovering,
            resume: stored.resume,
            done: stored.done,
            floor,
            files: stored.files,
            server_names: stored.server_names,
        })
    }

    /// Writes the cursor atomically (temp file + rename).
    pub fn save(&self, path: &Path) -> Result<(), SourceError> {
        write_durably(path, &self.to_bytes()?)
    }

    fn to_bytes(&self) -> Result<Vec<u8>, SourceError> {
        let stored = Stored {
            event_time: self
                .last
                .as_ref()
                .map(|p| p.event_time.format(TIME_FORMAT).to_string()),
            file_name: self
                .last
                .as_ref()
                .map(|p| p.file_name.clone())
                .unwrap_or_default(),
            offset: self.last.as_ref().map_or(0, |p| p.offset),
            row_seq: self.last.as_ref().map_or(0, |p| p.row_seq),
            sequence: self.sequence,
            recovering: self.recovering,
            version: VERSION,
            resume: self.resume.clone(),
            done: self.done.clone(),
            files: self.files.clone(),
            server_names: self.server_names.clone(),
            floor: self.floor.as_ref().map(|p| {
                (
                    p.event_time.format(TIME_FORMAT).to_string(),
                    p.file_name.clone(),
                    p.offset,
                    p.row_seq,
                )
            }),
        };
        serde_json::to_vec(&stored).map_err(|e| SourceError::Read(format!("encoding cursor: {e}")))
    }
}

/// Writes `path` whole or not at all, and only returns once it is on disk.
pub(crate) fn write_durably(path: &Path, body: &[u8]) -> Result<(), SourceError> {
    use std::io::Write;
    let tmp = beside(path, ".tmp");
    let write = || -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(body)?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)?;
        #[cfg(unix)]
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::File::open(dir)?.sync_all()?;
        }
        Ok(())
    };
    write().map_err(|e| SourceError::Read(format!("writing {}: {e}", path.display())))
}

fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// A numbered batch and the position after it, kept on disk from before the
/// batch leaves the source until that position is saved. After a crash the same
/// batch is sent again, so a sequence number never goes to another row: the
/// files are not read again, whatever changed in them or in the rules.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Staged {
    pub next: Cursor,
    pub events: Vec<AuditEvent>,
}

/// Where the batch of the cursor file `state_path` is kept.
pub(crate) fn pending_path(state_path: &Path) -> PathBuf {
    beside(state_path, ".pending")
}

fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

impl Staged {
    /// Call before handing the batch out. `committed` is the saved position,
    /// which also gets the numbers marked as used: whatever becomes of the
    /// batch file (disk fault, an older agent after a rollback), they are not
    /// given again.
    pub fn stage(&self, state_path: &Path, committed: &Cursor) -> Result<(), SourceError> {
        let position = self.next.to_bytes()?;
        let mut body = (position.len() as u64).to_le_bytes().to_vec();
        body.extend(position);
        for event in &self.events {
            body.extend(event.encode_length_delimited_to_vec());
        }
        body.extend(checksum(&body).to_le_bytes());
        write_durably(&pending_path(state_path), &body)?;
        Cursor {
            sequence: self.next.sequence,
            ..committed.clone()
        }
        .save(state_path)
    }

    /// Call once the batch is durably buffered.
    pub fn commit(&self, state_path: &Path) -> Result<(), SourceError> {
        self.next.save(state_path)?;
        discard(state_path)
    }

    /// The batch that was out when the process stopped, if its position was not
    /// saved yet. `cursor` is the saved one. A batch file that cannot be read
    /// is kept aside and returned second; its rows are read again under new
    /// numbers.
    pub fn recover(
        state_path: &Path,
        cursor: &Cursor,
    ) -> Result<(Option<Self>, Option<PathBuf>), SourceError> {
        let path = pending_path(state_path);
        let body = match std::fs::read(&path) {
            Ok(body) => body,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((None, None)),
            Err(e) => {
                return Err(SourceError::Read(format!(
                    "reading {}: {e}",
                    path.display()
                )))
            }
        };
        let Some(staged) = Self::decode(&body) else {
            let aside = beside(&path, &format!(".damaged-{}", crate::logs::now_unix_ms()));
            std::fs::rename(&path, &aside)
                .map_err(|e| SourceError::Read(format!("setting aside {}: {e}", path.display())))?;
            return Ok((None, Some(aside)));
        };
        // Saved already, or older than a later batch: nothing to send again.
        if staged.next == *cursor || staged.next.sequence < cursor.sequence {
            discard(state_path)?;
            return Ok((None, None));
        }
        Ok((Some(staged), None))
    }

    /// `None` when the file is not whole.
    fn decode(body: &[u8]) -> Option<Self> {
        let (body, sum) = body.split_at(body.len().checked_sub(8)?);
        if checksum(body).to_le_bytes() != sum {
            return None;
        }
        let length = u64::from_le_bytes(body.get(..8)?.try_into().ok()?);
        let end = usize::try_from(length).ok()?.checked_add(8)?;
        let next = Cursor::from_bytes(body.get(8..end)?).ok()?;
        let mut rest = body.get(end..)?;
        let mut events = Vec::new();
        while !rest.is_empty() {
            events.push(AuditEvent::decode_length_delimited(&mut rest).ok()?);
        }
        Some(Self { next, events })
    }
}

/// Removes the pending batch.
pub(crate) fn discard(state_path: &Path) -> Result<(), SourceError> {
    let path = pending_path(state_path);
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(SourceError::Read(format!(
            "removing {}: {e}",
            path.display()
        ))),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    #[test]
    fn round_trips_through_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.cursor");
        let cursor = Cursor {
            last: Some(Position {
                event_time: NaiveDate::from_ymd_opt(2024, 3, 1)
                    .unwrap()
                    .and_hms_nano_opt(1, 2, 3, 123_456_700)
                    .unwrap(),
                file_name: r"C:\SQLAudit\a_1.sqlaudit".into(),
                offset: 4096,
                row_seq: 3,
            }),
            sequence: 77,
            ..Cursor::default()
        };
        cursor.save(&path).unwrap();
        assert_eq!(Cursor::load(&path).unwrap(), cursor);
        // Overwrite keeps working and leaves no temp file.
        let next = Cursor {
            sequence: 78,
            ..cursor
        };
        next.save(&path).unwrap();
        assert_eq!(Cursor::load(&path).unwrap(), next);
        assert!(!dir.path().join("c.cursor.tmp").exists());
    }

    fn pos(offset: i64) -> Position {
        Position {
            event_time: NaiveDate::from_ymd_opt(2024, 3, 1)
                .unwrap()
                .and_hms_opt(1, 2, 3)
                .unwrap(),
            file_name: "f".into(),
            offset,
            row_seq: 1,
        }
    }

    fn at(time_s: u32, file: &str, offset: i64, row_seq: i64) -> Position {
        Position {
            event_time: NaiveDate::from_ymd_opt(2024, 3, 1)
                .unwrap()
                .and_hms_nano_opt(1, 2, time_s, 100)
                .unwrap(),
            file_name: file.into(),
            offset,
            row_seq,
        }
    }

    #[test]
    fn position_order_is_time_then_file_then_offset_then_row_seq() {
        // Time wins over file: a newer row in an older-named rotated file is still later.
        assert!(at(5, "z.sqlaudit", 9, 9) < at(6, "a.sqlaudit", 1, 1));
        // Same time: file, then offset, then row_seq.
        assert!(at(5, "a.sqlaudit", 9, 9) < at(5, "b.sqlaudit", 1, 1));
        assert!(at(5, "a.sqlaudit", 1, 9) < at(5, "a.sqlaudit", 2, 1));
        assert!(at(5, "a.sqlaudit", 2, 1) < at(5, "a.sqlaudit", 2, 2));
        // Sub-microsecond precision is part of the key.
        let mut later = at(5, "a.sqlaudit", 1, 1);
        later.event_time += chrono::Duration::nanoseconds(100);
        assert!(at(5, "a.sqlaudit", 1, 1) < later);
    }

    #[test]
    fn cursor_file_without_row_seq_resumes_after_the_whole_offset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.cursor");
        std::fs::write(
            &path,
            r#"{"event_time":"2024-03-01T01:02:03.123456700","file_name":"f","offset":8,"sequence":4}"#,
        )
        .unwrap();
        let last = Cursor::load(&path).unwrap().last.unwrap();
        assert_eq!(last.row_seq, i64::MAX);
        assert_eq!(last.offset, 8);
    }

    #[test]
    fn start_now_begins_after_the_newest_record() {
        let c = initial_cursor(StartFrom::Now, Some(pos(9)));
        assert_eq!(c.last, Some(pos(9)));
        assert_eq!(c.sequence, 0);
    }

    #[test]
    fn start_now_with_no_history_reads_everything_new() {
        assert_eq!(initial_cursor(StartFrom::Now, None), Cursor::default());
    }

    #[test]
    fn start_beginning_ignores_existing_history() {
        assert_eq!(
            initial_cursor(StartFrom::Beginning, Some(pos(9))),
            Cursor::default()
        );
    }

    #[test]
    fn empty_cursor_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.cursor");
        Cursor::default().save(&path).unwrap();
        assert_eq!(Cursor::load(&path).unwrap(), Cursor::default());
    }

    #[test]
    fn missing_file_is_a_fresh_cursor() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            Cursor::load(&dir.path().join("none")).unwrap(),
            Cursor::default()
        );
    }

    #[test]
    fn corrupt_file_is_an_error_not_a_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.cursor");
        std::fs::write(&path, "not json").unwrap();
        assert!(Cursor::load(&path).is_err());
    }

    #[test]
    fn old_cursor_without_recovering_loads_false_and_flag_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.cursor");
        std::fs::write(
            &path,
            r#"{"event_time":"2024-03-01T01:02:03.123456700","file_name":"f","offset":8,"sequence":4}"#,
        )
        .unwrap();
        assert!(!Cursor::load(&path).unwrap().recovering);
        let recovering = Cursor {
            sequence: 4,
            recovering: true,
            ..Cursor::default()
        };
        recovering.save(&path).unwrap();
        assert!(Cursor::load(&path).unwrap().recovering);
    }
}
