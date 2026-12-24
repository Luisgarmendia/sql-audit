//! Which audit files there are, and how far each one has been read.
//!
//! Every file of the folder is read on its own, with its own position, so
//! neither a second audit writing beside it nor a name with an earlier time can
//! hide records. Each poll compares the folder with the files already known.
//! Without a folder listing the whole pattern is read with one position.

use crate::pb::{AuditEvent, Category};
use crate::sqlserver_cursor::{file_key, Cursor, FileState, Stage};
use crate::sqlserver_paging::{settle, Pager, ReadError, Records};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The most files no audit writes that one poll identifies, and the most it
/// reads: a folder with thousands is taken a few at a time.
const FILES_PER_POLL: usize = 64;

/// The files of the audit path at one poll.
#[derive(Debug, Clone, Default)]
pub(crate) struct Listing {
    pub files: Vec<String>,
    /// Files SQL Server says an audit of this instance is writing, asked after
    /// the files were listed.
    pub current: Vec<String>,
}

/// The audit folder as SQL Server shows it.
pub(crate) trait Folder: Records {
    /// `None` when SQL Server does not let the files be listed.
    async fn list(&mut self) -> Result<Option<Listing>, ReadError>;

    /// The names this instance goes by.
    async fn server_names(&mut self) -> Result<Vec<String>, ReadError>;

    /// `server_instance_name` of the first record of `file`; `None` when it has
    /// no record.
    async fn instance_of(&mut self, file: &str) -> Result<Option<String>, ReadError>;

    /// What the following [`Records`] reads cover: one file, or the pattern.
    fn target(&mut self, file: Option<&str>);
}

/// What one poll read.
#[derive(Debug, Default)]
pub(crate) struct Poll {
    pub next: Cursor,
    pub events: Vec<AuditEvent>,
    /// There may be more to read right away.
    pub full: bool,
    pub rows: usize,
    /// Files that are gone before they were read to the end.
    pub warnings: Vec<String>,
    /// A file that could not be read; the others were.
    pub error: Option<String>,
}

/// The read state that does not need to survive a restart.
#[derive(Debug, Default)]
pub(crate) struct Tracker {
    whole: Pager,
    files: HashMap<String, Pager>,
    /// The file read last, so that no file waits behind a busy one.
    last: Option<String>,
}

fn base_name(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or(path)
        .to_lowercase()
}

fn warning(file: &str) -> String {
    format!("audit file {file} was removed before it was read to the end; records may be missing")
}

/// The first view of the folder, from the single position that was kept before:
/// files older than it are already read, the rest are read from it on.
fn adopt(cursor: &Cursor, listing: &Listing) -> (BTreeMap<String, FileState>, Vec<String>) {
    let at = cursor
        .resume
        .as_ref()
        .map(|b| b.file.clone())
        .or_else(|| cursor.last.as_ref().map(|p| p.file_name.clone()));
    let current: Vec<String> = listing.current.iter().map(|f| base_name(f)).collect();
    let mut files = BTreeMap::new();
    for file in &listing.files {
        let older = at.as_ref().is_some_and(|at| {
            let (key, of) = (file_key(file), file_key(at));
            key > 0 && of > 0 && key < of
        });
        let mut state = FileState::default();
        if !older {
            if at.as_ref().map(|a| base_name(a)) == Some(base_name(file)) {
                state.resume.clone_from(&cursor.resume);
            }
            state.done.clone_from(&cursor.done);
            state.floor.clone_from(&cursor.floor);
        } else if current.contains(&base_name(file)) {
            // Still being written: what is newer than the old position is new.
            state.floor.clone_from(&cursor.last);
        } else {
            state.stage = Stage::Finished;
        }
        files.insert(file.clone(), state);
    }
    let lost = cursor.resume.as_ref().filter(|b| {
        !listing
            .files
            .iter()
            .any(|f| base_name(f) == base_name(&b.file))
    });
    (files, lost.map(|b| warning(&b.file)).into_iter().collect())
}

/// Whether a file not seen before is one of this instance's. A file one of its
/// audits is writing is; any other says it in its records.
async fn identify(
    folder: &mut impl Folder,
    file: &str,
    state: &mut FileState,
    current: bool,
    names: &[String],
) -> Result<(), ReadError> {
    if current {
        state.stage = Stage::Open;
        return Ok(());
    }
    state.stage = match folder.instance_of(file).await? {
        // A record without the name is not proof of another server.
        Some(name) if name.is_empty() || names.iter().any(|n| n.eq_ignore_ascii_case(&name)) => {
            Stage::Open
        }
        Some(_) => Stage::Ignored,
        None if state.stage == Stage::Empty => Stage::Finished,
        None => Stage::Empty,
    };
    Ok(())
}

impl Tracker {
    /// Reads what is new: up to about `batch` records after `cursor`.
    pub(crate) async fn poll(
        &mut self,
        folder: &mut impl Folder,
        cursor: &Cursor,
        batch: usize,
        instance_id: &str,
        categories: &[Category],
    ) -> Result<Poll, String> {
        folder.target(None);
        let listing = folder.list().await.map_err(ReadError::message)?;
        match listing.filter(|l| !l.files.is_empty()) {
            Some(listing) => {
                self.by_file(folder, cursor, batch, instance_id, categories, listing)
                    .await
            }
            None => {
                self.pattern(folder, cursor, batch, instance_id, categories)
                    .await
            }
        }
    }

    /// One position over every file of the pattern, as before files were told
    /// apart.
    async fn pattern(
        &mut self,
        folder: &mut impl Folder,
        cursor: &Cursor,
        batch: usize,
        instance_id: &str,
        categories: &[Category],
    ) -> Result<Poll, String> {
        self.files.clear();
        let mut from = cursor.clone();
        from.files = None;
        let page = self.whole.page(folder, &from, batch).await?;
        let (next, events) = settle(&from, &page, instance_id, categories);
        Ok(Poll {
            next,
            events,
            full: page.full,
            rows: page.rows.len(),
            ..Poll::default()
        })
    }

    async fn by_file(
        &mut self,
        folder: &mut impl Folder,
        cursor: &Cursor,
        batch: usize,
        instance_id: &str,
        categories: &[Category],
        listing: Listing,
    ) -> Result<Poll, String> {
        let mut poll = Poll {
            next: cursor.clone(),
            ..Poll::default()
        };
        for name in folder.server_names().await.map_err(ReadError::message)? {
            if !poll.next.server_names.contains(&name) {
                poll.next.server_names.push(name);
            }
        }
        let mut files = match &cursor.files {
            Some(files) => files.clone(),
            None => {
                let (files, warnings) = adopt(cursor, &listing);
                poll.warnings = warnings;
                files
            }
        };
        // Files that are gone, and files that are new.
        let present: HashSet<&String> = listing.files.iter().collect();
        files.retain(|file, state| {
            let listed = present.contains(file);
            if !listed && matches!(state.stage, Stage::Open | Stage::Closing) {
                poll.warnings.push(warning(file));
            }
            listed
        });
        self.files.retain(|file, _| files.contains_key(file));
        for file in &listing.files {
            files.entry(file.clone()).or_default();
        }
        let current: Vec<String> = listing.current.iter().map(|f| base_name(f)).collect();
        let mut identified = 0;
        for (file, state) in &mut files {
            if matches!(state.stage, Stage::Unidentified | Stage::Empty) {
                let is_current = current.contains(&base_name(file));
                if !is_current {
                    if identified == FILES_PER_POLL {
                        poll.full = true;
                        continue;
                    }
                    identified += 1;
                }
                match identify(folder, file, state, is_current, &poll.next.server_names).await {
                    Ok(()) => {}
                    Err(error) => {
                        folder.reconnect();
                        poll.error.get_or_insert(error.message());
                    }
                }
            }
        }

        let mut open: Vec<String> = files
            .iter()
            .filter(|(_, s)| matches!(s.stage, Stage::Open | Stage::Closing))
            .map(|(file, _)| file.clone())
            .collect();
        open.sort_by_key(|f| (file_key(f), f.clone()));
        let after = self
            .last
            .as_ref()
            .and_then(|last| open.iter().position(|f| f == last))
            .map_or(0, |i| i + 1);
        if !open.is_empty() {
            let len = open.len();
            open.rotate_left(after % len);
        }
        let mut closed = 0;
        for file in open {
            if poll.events.len() >= batch {
                poll.full = true;
                break;
            }
            if !current.contains(&base_name(&file)) {
                if closed == FILES_PER_POLL {
                    // Without a written file none gets finished: no hurry then.
                    poll.full |= !current.is_empty();
                    continue;
                }
                closed += 1;
            }
            let Some(state) = files.get_mut(&file) else {
                continue;
            };
            let mut at = Cursor {
                last: cursor.last.clone(),
                resume: state.resume.clone(),
                done: state.done.clone(),
                floor: state.floor.clone(),
                ..Cursor::default()
            };
            folder.target(Some(&file));
            let pager = self.files.entry(file.clone()).or_default();
            let page = match pager.page(folder, &at, batch).await {
                Ok(page) => page,
                Err(error) => {
                    folder.reconnect();
                    poll.error.get_or_insert(error);
                    self.last = Some(file);
                    continue;
                }
            };
            at.sequence = poll.next.sequence;
            let (read, events) = settle(&at, &page, instance_id, categories);
            state.resume = read.resume;
            state.done = read.done;
            poll.next.sequence = read.sequence;
            poll.next.last = poll.next.last.take().max(read.last);
            poll.rows += page.rows.len();
            poll.full |= page.full;
            // A file no audit writes is finished once two polls found its end.
            // When SQL Server names no file at all it says nothing about which
            // ones are closed, so none is.
            if current.is_empty() || current.contains(&base_name(&file)) || !events.is_empty() {
                state.stage = Stage::Open;
            } else if !page.full {
                if state.stage == Stage::Closing {
                    *state = FileState {
                        stage: Stage::Finished,
                        ..FileState::default()
                    };
                } else {
                    state.stage = Stage::Closing;
                }
            }
            poll.events.extend(events);
            self.last = Some(file);
        }
        folder.target(None);
        poll.next.files = Some(files);
        // What an agent without per-file positions reads after a rollback: it
        // starts after the newest record delivered.
        poll.next.resume = None;
        poll.next.done = Vec::new();
        poll.next.floor.clone_from(&poll.next.last);
        Ok(poll)
    }
}
