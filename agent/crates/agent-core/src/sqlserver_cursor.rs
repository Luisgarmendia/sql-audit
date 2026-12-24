//! Persisted read position of the SQL Server source (S8: restarts never re-emit or skip).

use crate::source::SourceError;
use chrono::NaiveDateTime;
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
        let stored: Stored = serde_json::from_str(&text)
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
            resume: stored.resume,
            done: stored.done,
            floor,
            files: stored.files,
            server_names: stored.server_names,
        })
    }

    /// Writes the cursor atomically (temp file + rename).
    pub fn save(&self, path: &Path) -> Result<(), SourceError> {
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
        let body = serde_json::to_vec(&stored)
            .map_err(|e| SourceError::Read(format!("encoding cursor: {e}")))?;
        let mut tmp: PathBuf = path.to_path_buf();
        let mut name = tmp
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_default();
        name.push(".tmp");
        tmp.set_file_name(name);
        std::fs::write(&tmp, body)
            .and_then(|()| std::fs::rename(&tmp, path))
            .map_err(|e| SourceError::Read(format!("writing cursor file: {e}")))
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
}
