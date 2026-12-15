//! Persisted read position of the SQL Server source (S8: restarts never re-emit or skip).

use crate::source::SourceError;
use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const TIME_FORMAT: &str = "%Y-%m-%dT%H:%M:%S%.9f";

/// Position of the last emitted row: (event_time, file_name, audit_file_offset),
/// plus the per-instance sequence counter derived alongside it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cursor {
    pub last: Option<Position>,
    pub sequence: u64,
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
            last: newest,
            sequence: 0,
        },
        StartFrom::Beginning => Cursor::default(),
    }
}

/// Ordering key of an audit row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Position {
    pub event_time: NaiveDateTime,
    pub file_name: String,
    pub offset: i64,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    event_time: Option<String>,
    file_name: String,
    offset: i64,
    sequence: u64,
}

impl Cursor {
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
                event_time: NaiveDateTime::parse_from_str(&t, TIME_FORMAT)
                    .map_err(|e| SourceError::Read(format!("corrupt cursor time: {e}")))?,
                file_name: stored.file_name,
                offset: stored.offset,
            }),
            None => None,
        };
        Ok(Self {
            last,
            sequence: stored.sequence,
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
            sequence: self.sequence,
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
            }),
            sequence: 77,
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
        }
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
