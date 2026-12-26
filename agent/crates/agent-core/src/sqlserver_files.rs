//! Which audit files there are, and how far each one has been read.
//!
//! Every file of the folder is read on its own, with its own position, so
//! neither a second audit writing beside it nor a name with an earlier time can
//! hide records. Each poll compares the folder with the files already known.
//! Without a folder listing, from the start, the whole pattern is read with one
//! position.
//!
//! What SQL Server says about the folder can be missing, late or wrong, so no
//! answer makes the agent forget a position, and no file is closed for good:
//! one that is finished keeps its position and is read again when anything says
//! it may have grown, and now and then anyway.

use crate::pb::{AuditEvent, Category};
use crate::sqlserver_cursor::{file_key, Cursor, Facts, FileState, Stage};
use crate::sqlserver_paging::{settle, Pager, ReadError, Records};
use chrono::{Datelike, NaiveDateTime};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The most files no audit writes that one poll identifies, and the most it
/// reads: a folder with thousands is taken a few at a time.
const FILES_PER_POLL: usize = 64;
/// A file no audit writes is finished once its end was found, and found again
/// this much later, with nothing changed in between.
const QUIET_MS: i64 = 10 * 60 * 1000;
/// How often a finished, empty or ignored file is looked at again whatever the
/// listing says about it.
const RECHECK_MS: i64 = 60 * 60 * 1000;
/// An ignored file that keeps changing is not asked about more often.
const IGNORED_RECHECK_MS: i64 = 60 * 1000;
/// How long a file must be missing from the listings before it is reported.
const GONE_MS: i64 = 60 * 1000;
/// How long the position of a file that is missing is remembered: listings can
/// be short, and forgetting a position sends its rows again.
const FORGET_MS: i64 = 24 * 60 * 60 * 1000;
/// After this long one poll starts no further file.
const BUDGET_MS: i64 = 60 * 1000;
/// A file whose last read found nothing new is asked again after this long,
/// then after twice as long each time, up to four minutes, while the listing
/// still shows the same facts. SQL Server can keep a listing stale while an
/// audit holds its open file, so the capped wait bounds how long unseen growth
/// of a named open file can go unnoticed; a changed listing wakes it at once.
const IDLE_MS: (i64, i64) = (5 * 1000, 4 * 60 * 1000);
/// The same for a file whose query timed out.
const SLOW_MS: (i64, i64) = (60 * 1000, 60 * 60 * 1000);

/// A file that is not asked about for a while.
#[derive(Debug)]
struct Later {
    until: i64,
    delay: i64,
    /// A file listed differently is asked about at once.
    facts: Option<Facts>,
    /// It was put off while an audit named it as its open file. A file that
    /// becomes named is read before it is put off again.
    named: bool,
}

fn put_off(
    later: &mut HashMap<String, Later>,
    file: &str,
    facts: Option<&Facts>,
    now: i64,
    (first, most): (i64, i64),
    named: bool,
) {
    let delay = match later.get(file) {
        Some(old) if old.facts.as_ref() == facts && old.named == named => (old.delay * 2).min(most),
        _ => first,
    };
    later.insert(
        file.to_string(),
        Later {
            until: now + delay,
            delay,
            facts: facts.cloned(),
            named,
        },
    );
}

fn waits(later: &HashMap<String, Later>, file: &str, facts: Option<&Facts>, now: i64) -> bool {
    later.get(file).is_some_and(|l| {
        now > l.until.saturating_sub(l.delay) && now < l.until && l.facts.as_ref() == facts
    })
}

/// Whether a named file waits still from a look taken while it was named.
fn named_waits(
    later: &HashMap<String, Later>,
    file: &str,
    facts: Option<&Facts>,
    now: i64,
) -> bool {
    later.get(file).is_some_and(|l| {
        l.named
            && now > l.until.saturating_sub(l.delay)
            && now < l.until
            && l.facts.as_ref() == facts
    })
}

/// A file of the folder as the listing shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Listed {
    pub path: String,
    /// `None` when the listing gives names only.
    pub facts: Option<Facts>,
}

/// Coverage facts measured from one folder listing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Coverage {
    pub audit_files: u32,
    pub oldest_file_unix_ms: i64,
    pub total_file_bytes: i64,
}

fn parsed_time_unix_ms(text: &str) -> Option<(i64, i32)> {
    let text = text.trim();
    let text = text.strip_suffix('Z').unwrap_or(text);
    let time = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f")
        .or_else(|_| NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S"))
        .ok()?;
    Some((time.and_utc().timestamp_millis(), time.year()))
}

fn usable_time_unix_ms(text: &str) -> Option<i64> {
    let (ms, year) = parsed_time_unix_ms(text)?;
    (year >= 2000).then_some(ms)
}

/// Creation time when usable; otherwise the audit file name's timestamp, then
/// the last write time as a conservative estimate (never the 1601 placeholder).
fn file_time_unix_ms(path: &str, facts: &Facts) -> Option<i64> {
    usable_time_unix_ms(&facts.created)
        .or_else(|| filename_time_unix_ms(path))
        .or_else(|| usable_time_unix_ms(&facts.written))
}

/// Audit file names end with `_<creation ticks>.sqlaudit`, 100 ns ticks since 1601.
fn filename_time_unix_ms(path: &str) -> Option<i64> {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let lower = name.to_ascii_lowercase();
    lower.strip_suffix(".sqlaudit")?;
    let stem = &name[..name.len() - 9];
    let digits = stem.rsplit('_').next()?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let ticks: i64 = digits.parse().ok()?;
    let ms = ticks.checked_div(10_000)?.checked_sub(11_644_473_600_000)?;
    let year = chrono::DateTime::from_timestamp_millis(ms)?.year();
    (2000..=9999).contains(&year).then_some(ms)
}

fn coverage_of(listing: &Listing) -> Coverage {
    let mut oldest: Option<i64> = None;
    let mut total_file_bytes = 0i64;
    for file in &listing.files {
        let Some(facts) = &file.facts else { continue };
        total_file_bytes = total_file_bytes.saturating_add(facts.size.max(0));
        if let Some(time) = file_time_unix_ms(&file.path, facts) {
            oldest = Some(oldest.map_or(time, |old| old.min(time)));
        }
    }
    Coverage {
        audit_files: u32::try_from(listing.files.len()).unwrap_or(u32::MAX),
        oldest_file_unix_ms: oldest.unwrap_or(0),
        total_file_bytes,
    }
}

/// What SQL Server says about the audit path at one poll.
#[derive(Debug, Clone, Default)]
pub(crate) struct Listing {
    pub files: Vec<Listed>,
    /// Files an audit of this instance is writing, asked after the files were
    /// listed; `None` when that could not be asked.
    pub current: Option<Vec<String>>,
    /// Why part of the answer is missing.
    pub problem: Option<String>,
}

/// The audit folder as SQL Server shows it.
pub(crate) trait Folder: Records {
    /// `Ok(None)` when this server or login cannot list files at all.
    async fn list(&mut self) -> Result<Option<Listing>, ReadError>;

    /// The names this instance goes by.
    async fn server_names(&mut self) -> Result<Vec<String>, ReadError>;

    /// `server_instance_name` of the first record of `file`; `None` when it has
    /// no record.
    async fn instance_of(&mut self, file: &str) -> Result<Option<String>, ReadError>;

    /// What the following [`Records`] reads cover: one file, or the pattern.
    fn target(&mut self, file: Option<&str>);

    /// Milliseconds since the Unix epoch.
    fn now_ms(&self) -> i64;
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
    /// Files now taken as another server's: each is said once.
    pub ignored: Vec<String>,
    /// What could not be listed or read; what could, was.
    pub error: Option<String>,
    /// The listing came back with no file at all.
    pub empty: bool,
    /// Coverage facts of the listing this poll read, when it listed the folder.
    pub coverage: Option<Coverage>,
    /// The whole pattern was read with one position instead of per-file positions.
    pub whole_pattern: bool,
}

/// The read state that does not need to survive a restart.
#[derive(Debug, Default)]
pub(crate) struct Tracker {
    whole: Pager,
    files: HashMap<String, Pager>,
    /// Files with nothing new, and files whose query timed out.
    idle: HashMap<String, Later>,
    slow: HashMap<String, Later>,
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
    format!(
        "audit file {file} was removed before it was confirmed read to the end; \
         records may be missing"
    )
}

fn timed_out(message: &str) -> bool {
    message.contains("timed out")
}

/// The first view of the folder, from the single position that was kept before:
/// files older than it are already read, the rest are read from it on.
fn adopt(
    cursor: &Cursor,
    listing: &Listing,
    now: i64,
) -> (BTreeMap<String, FileState>, Vec<String>) {
    let at = cursor
        .resume
        .as_ref()
        .map(|b| b.file.clone())
        .or_else(|| cursor.last.as_ref().map(|p| p.file_name.clone()));
    let current: Vec<String> = listing
        .current
        .iter()
        .flatten()
        .map(|f| base_name(f))
        .collect();
    let mut files = BTreeMap::new();
    for listed in &listing.files {
        let file = &listed.path;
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
        } else {
            // What is newer than the old position is new, whenever this file
            // is read again.
            state.floor.clone_from(&cursor.last);
            if !current.contains(&base_name(file)) {
                state.stage = Stage::Finished;
                // Delivered before there were positions by file.
                state.read = true;
                state.facts.clone_from(&listed.facts);
            }
        }
        state.checked = Some(now);
        files.insert(file.clone(), state);
    }
    let lost = cursor.resume.as_ref().filter(|b| {
        !listing
            .files
            .iter()
            .any(|f| base_name(&f.path) == base_name(&b.file))
    });
    (files, lost.map(|b| warning(&b.file)).into_iter().collect())
}

/// What a listed file's state becomes before anything is read: everything that
/// may mean there is more in it wakes it.
///
/// Size and times only ever wake a file; no position is discarded for them. SQL
/// Server truncates a preallocated file when it closes it, so smaller does not
/// mean another file, and a name carries the audit and the time it was created,
/// so it is not used twice.
fn wake(state: &mut FileState, named: bool, facts: Option<&Facts>, now: i64) {
    let changed = state.facts.as_ref().is_some_and(|old| Some(old) != facts);
    let since = now.saturating_sub(state.checked.unwrap_or(0));
    if named || changed {
        state.ended = false;
        state.read = false;
    } else if state.ended {
        // An empty answer is no proof: SQL Server gives it for a deleted file
        // too. The file is listed again as it was, so the answer was about it.
        // One that gave no row ever, and has room for records, may hold some
        // the listing does not show yet.
        state.read |=
            state.has_position() || state.floor.is_some() || facts.is_some_and(|f| f.size == 0);
    }
    match state.stage {
        Stage::Finished if named || changed || (since >= RECHECK_MS && state.has_position()) => {
            state.stage = Stage::Open;
        }
        Stage::Ignored if named => state.stage = Stage::Open,
        Stage::Ignored if (changed && since >= IGNORED_RECHECK_MS) || since >= RECHECK_MS => {
            state.stage = Stage::Unidentified;
        }
        Stage::Empty if named => state.stage = Stage::Open,
        Stage::Empty if changed || since >= RECHECK_MS => state.stage = Stage::Unidentified,
        Stage::Closing if named || changed => {
            state.stage = Stage::Open;
        }
        _ => {}
    }
    if facts.is_some() {
        state.facts = facts.cloned();
    }
}

/// Whether a file no audit writes is one of this instance's: it says so in its
/// records. Returns the name of
/// the other server when it is one.
async fn identify(
    folder: &mut impl Folder,
    file: &str,
    state: &mut FileState,
    names: &[String],
    now: i64,
) -> Result<Option<String>, ReadError> {
    let found = folder.instance_of(file).await?;
    state.checked = Some(now);
    match found {
        None => state.stage = Stage::Empty,
        // A record without the name is not proof of another server.
        Some(name) if name.is_empty() || names.iter().any(|n| n.eq_ignore_ascii_case(&name)) => {
            state.stage = Stage::Open;
        }
        // Without the names of this server nothing is another's.
        Some(_) if names.is_empty() => {}
        Some(name) => {
            state.stage = Stage::Ignored;
            return Ok(Some(name));
        }
    }
    Ok(None)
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
        let listed = folder.list().await;
        let empty = matches!(&listed, Ok(Some(listing)) if listing.files.is_empty());
        let listing = match listed {
            Ok(Some(listing)) if !listing.files.is_empty() => Ok(listing),
            // A path that never had positions by file may be read as one.
            Ok(_) if cursor.files.is_none() => {
                return self
                    .pattern(folder, cursor, batch, instance_id, categories)
                    .await;
            }
            Ok(Some(_)) => Err("the listing of the audit folder came back empty".to_string()),
            Ok(None) => Err(
                "the audit files cannot be listed any more (SQL Server 2017 and \
                             VIEW SERVER STATE are needed)"
                    .to_string(),
            ),
            Err(error) if cursor.files.is_none() => {
                folder.reconnect();
                return Err(error.message());
            }
            Err(error) => {
                folder.reconnect();
                Err(format!(
                    "the audit files cannot be listed: {}",
                    error.message()
                ))
            }
        };
        let mut poll = self
            .by_file(folder, cursor, batch, instance_id, categories, listing)
            .await?;
        poll.empty = empty;
        Ok(poll)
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
        let page = self.whole.page(folder, cursor, batch).await?;
        let (next, events) = settle(cursor, &page, instance_id, categories);
        let mut poll = Poll {
            next,
            events,
            full: page.full,
            rows: page.rows.len(),
            whole_pattern: true,
            ..Poll::default()
        };
        finish_recovery(cursor, &mut poll);
        Ok(poll)
    }

    async fn by_file(
        &mut self,
        folder: &mut impl Folder,
        cursor: &Cursor,
        batch: usize,
        instance_id: &str,
        categories: &[Category],
        listing: Result<Listing, String>,
    ) -> Result<Poll, String> {
        let started = folder.now_ms();
        let recovering = cursor.recovering;
        let mut poll = Poll {
            next: cursor.clone(),
            ..Poll::default()
        };
        if let Ok(listing) = &listing {
            poll.coverage = Some(coverage_of(listing));
        }
        match folder.server_names().await {
            Ok(names) => {
                for name in names {
                    if !poll.next.server_names.contains(&name) {
                        poll.next.server_names.push(name);
                    }
                }
            }
            Err(error) => {
                folder.reconnect();
                poll.error = Some(error.message());
            }
        }
        let (listing, unlisted) = match listing {
            Ok(listing) => (Some(listing), None),
            Err(why) => (None, Some(why)),
        };
        let current: Option<Vec<String>> = listing
            .as_ref()
            .and_then(|l| l.current.as_ref())
            .map(|files| files.iter().map(|f| base_name(f)).collect());
        let named = |file: &str| {
            current
                .as_ref()
                .is_some_and(|c| c.contains(&base_name(file)))
        };
        let mut files = match (&cursor.files, &listing) {
            (Some(files), _) => files.clone(),
            (None, Some(listing)) => {
                let (files, warnings) = adopt(cursor, listing, started);
                poll.warnings = warnings;
                files
            }
            (None, None) => BTreeMap::new(),
        };
        if let Some(why) = unlisted {
            poll.error.get_or_insert(why);
        }
        let mut listed_facts: HashSet<String> = HashSet::new();
        if let Some(listing) = &listing {
            if let Some(problem) = &listing.problem {
                poll.error.get_or_insert_with(|| problem.clone());
            }
            let present: HashSet<&str> = listing.files.iter().map(|f| f.path.as_str()).collect();
            // A listing can be short: a file is reported after being missing for
            // a while, and forgotten only much later.
            files.retain(|file, state| {
                if present.contains(file.as_str()) {
                    state.missing = None;
                    state.warned = false;
                    return true;
                }
                let gone = started.saturating_sub(*state.missing.get_or_insert(started));
                let unread = !state.read && state.stage != Stage::Ignored;
                if unread && !state.warned && gone >= GONE_MS {
                    state.warned = true;
                    poll.warnings.push(warning(file));
                }
                gone < FORGET_MS
            });
            for listed in &listing.files {
                if listed.facts.is_some() {
                    listed_facts.insert(listed.path.clone());
                } else {
                    // A listing of names alone cannot show a change: ask again.
                    self.idle.remove(&listed.path);
                }
                let state = files.entry(listed.path.clone()).or_default();
                wake(state, named(&listed.path), listed.facts.as_ref(), started);
            }
        }
        self.files.retain(|file, _| files.contains_key(file));
        self.idle.retain(|file, _| files.contains_key(file));
        self.slow.retain(|file, _| files.contains_key(file));

        // A written file needs no question, and is read at once.
        for (file, state) in &mut files {
            if state.stage == Stage::Unidentified && named(file) {
                state.stage = Stage::Open;
            }
        }

        // The known files first, so that one that does not answer the question
        // whose it is holds back none; then the ones just found to be ours.
        let mut closed = 0;
        let mut found = HashSet::new();
        for newly in [false, true] {
            if newly {
                let mut identified = 0;
                for (file, state) in &mut files {
                    if state.stage != Stage::Unidentified
                        || state.missing.is_some()
                        || (!recovering && waits(&self.slow, file, state.facts.as_ref(), started))
                    {
                        continue;
                    }
                    let late = folder.now_ms().saturating_sub(started) >= BUDGET_MS;
                    if identified == FILES_PER_POLL || late {
                        poll.full = true;
                        break;
                    }
                    identified += 1;
                    let names = poll.next.server_names.clone();
                    match identify(folder, file, state, &names, started).await {
                        Ok(Some(server)) => {
                            if !state.told {
                                state.told = true;
                                poll.ignored.push(format!("{file} (server {server})"));
                            }
                        }
                        Ok(None) => {
                            self.slow.remove(file);
                            state.ended = state.stage == Stage::Empty && current.is_some();
                            state.read = false;
                            if state.stage == Stage::Open {
                                found.insert(file.clone());
                            }
                        }
                        Err(error) => {
                            folder.reconnect();
                            let message = error.message();
                            let hung = timed_out(&message);
                            poll.error.get_or_insert(message);
                            // One per poll: the rest are asked at the next.
                            if hung {
                                put_off(
                                    &mut self.slow,
                                    file,
                                    state.facts.as_ref(),
                                    started,
                                    SLOW_MS,
                                    false,
                                );
                                poll.full = true;
                                break;
                            }
                        }
                    }
                }
            }
            // A file that is not listed, and that no audit is said to write, is left
            // alone: it is read again if it comes back.
            let due = |file: &str, state: &FileState| match state.stage {
                _ if state.missing.is_some() && !named(file) => false,
                // During recovery every existing file must be scanned, so quiet
                // and idle waits do not postpone them until the pass drains.
                Stage::Open => {
                    if recovering {
                        true
                    } else if named(file) {
                        !(listed_facts.contains(file)
                            && named_waits(&self.idle, file, state.facts.as_ref(), started))
                    } else {
                        !(waits(&self.idle, file, state.facts.as_ref(), started)
                            || waits(&self.slow, file, state.facts.as_ref(), started))
                    }
                }
                Stage::Closing => {
                    recovering
                        || (started.saturating_sub(state.checked.unwrap_or(0)) >= QUIET_MS
                            && !waits(&self.slow, file, state.facts.as_ref(), started))
                }
                _ => false,
            };
            let mut open: Vec<String> = files
                .iter()
                .filter(|(file, s)| due(file, s) && (!newly || found.contains(*file)))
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
            for file in open {
                let late = folder.now_ms().saturating_sub(started) >= BUDGET_MS;
                if poll.events.len() >= batch || late {
                    poll.full = true;
                    break;
                }
                let is_named = named(&file);
                if !is_named {
                    if closed == FILES_PER_POLL {
                        // Without a written file none gets finished: no hurry then.
                        poll.full |= current.as_ref().is_some_and(|c| !c.is_empty());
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
                    recovering: cursor.recovering,
                    ..Cursor::default()
                };
                folder.target(Some(&file));
                let pager = self.files.entry(file.clone()).or_default();
                let page = match pager.page(folder, &at, batch).await {
                    Ok(page) => page,
                    Err(error) => {
                        folder.reconnect();
                        let hung = timed_out(&error);
                        // A file already seen missing is expected to fail.
                        if state.missing.is_none() {
                            poll.error.get_or_insert(error);
                        }
                        if hung && !is_named {
                            put_off(
                                &mut self.slow,
                                &file,
                                state.facts.as_ref(),
                                started,
                                SLOW_MS,
                                false,
                            );
                        }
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
                // When SQL Server names no file at all it says nothing about which
                // ones are closed, so none is.
                let unknown = current.as_ref().map_or(true, Vec::is_empty);
                if unknown || is_named || !events.is_empty() || page.full {
                    state.stage = Stage::Open;
                } else if state.stage == Stage::Closing {
                    state.stage = Stage::Finished;
                    state.checked = Some(started);
                } else {
                    state.stage = Stage::Closing;
                    state.checked = Some(started);
                }
                let nothing_new = events.is_empty() && !page.full;
                state.ended = nothing_new && !is_named && current.is_some();
                // What was confirmed stays until something says there is more.
                state.read &= nothing_new && !is_named;
                self.slow.remove(&file);
                if nothing_new && listing.is_some() && listed_facts.contains(&file) {
                    put_off(
                        &mut self.idle,
                        &file,
                        state.facts.as_ref(),
                        started,
                        IDLE_MS,
                        is_named,
                    );
                } else {
                    self.idle.remove(&file);
                }
                poll.events.extend(events);
                self.last = Some(file);
            }
        }
        folder.target(None);

        poll.next.files = Some(files);
        // What an agent without per-file positions reads after a rollback: it
        // starts after the newest record delivered.
        poll.next.resume = None;
        poll.next.done = Vec::new();
        poll.next.floor.clone_from(&poll.next.last);
        finish_recovery(cursor, &mut poll);
        Ok(poll)
    }
}

/// Ends the recovery pass once a complete poll found nothing left to emit: not
/// full (more pages or files were not cut off), no read error and no events.
fn finish_recovery(cursor: &Cursor, poll: &mut Poll) {
    if cursor.recovering && !poll.full && poll.events.is_empty() && poll.error.is_none() {
        poll.next.recovering = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn facts(size: i64, created: &str) -> Option<Facts> {
        Some(Facts {
            size,
            created: created.into(),
            written: String::new(),
        })
    }

    fn facts_with(size: i64, created: &str, written: &str) -> Option<Facts> {
        Some(Facts {
            size,
            created: created.into(),
            written: written.into(),
        })
    }

    fn ms(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> i64 {
        NaiveDate::from_ymd_opt(year, month, day)
            .unwrap()
            .and_hms_opt(hour, minute, second)
            .unwrap()
            .and_utc()
            .timestamp_millis()
    }

    #[test]
    fn coverage_uses_file_count_size_and_oldest_creation_time() {
        let listing = Listing {
            files: vec![
                Listed {
                    path: "b.sqlaudit".into(),
                    facts: facts(250, "2024-03-01T10:00:00.1234567"),
                },
                Listed {
                    path: "a.sqlaudit".into(),
                    facts: facts(100, "2024-02-01T09:30:00"),
                },
                Listed {
                    path: "names-only.sqlaudit".into(),
                    facts: None,
                },
            ],
            ..Default::default()
        };
        let coverage = coverage_of(&listing);
        let oldest = NaiveDate::from_ymd_opt(2024, 2, 1)
            .unwrap()
            .and_hms_opt(9, 30, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis();
        assert_eq!(coverage.audit_files, 3);
        assert_eq!(coverage.total_file_bytes, 350);
        assert_eq!(coverage.oldest_file_unix_ms, oldest);

        // No usable size or creation time leaves zero, not a guess.
        let names_only = Listing {
            files: vec![Listed {
                path: "x.sqlaudit".into(),
                facts: None,
            }],
            ..Default::default()
        };
        assert_eq!(
            coverage_of(&names_only),
            Coverage {
                audit_files: 1,
                oldest_file_unix_ms: 0,
                total_file_bytes: 0,
            }
        );
    }

    #[test]
    fn linux_placeholder_creation_uses_the_oldest_last_write_time() {
        let listing = Listing {
            files: vec![
                Listed {
                    path: "old.sqlaudit".into(),
                    facts: facts_with(100, "1601-01-01T00:00:00", "2024-02-01T09:00:00"),
                },
                Listed {
                    path: "new.sqlaudit".into(),
                    facts: facts_with(200, "1601-01-01T00:00:00.0000000", "2024-03-01T10:00:00"),
                },
            ],
            ..Default::default()
        };
        let coverage = coverage_of(&listing);
        assert_eq!(coverage.audit_files, 2);
        assert_eq!(coverage.total_file_bytes, 300);
        assert_eq!(coverage.oldest_file_unix_ms, ms(2024, 2, 1, 9, 0, 0));
        assert!(coverage.oldest_file_unix_ms > 0, "never a 1601 value");
    }

    #[test]
    fn usable_windows_creation_time_wins_over_last_write_time() {
        let listing = Listing {
            files: vec![Listed {
                path: "w_GUID_0_134426548944910000.sqlaudit".into(),
                facts: facts_with(100, "2024-02-01T09:00:00.1234567", "2024-03-01T10:00:00"),
            }],
            ..Default::default()
        };
        let coverage = coverage_of(&listing);
        assert_eq!(
            coverage.oldest_file_unix_ms,
            NaiveDate::from_ymd_opt(2024, 2, 1)
                .unwrap()
                .and_hms_nano_opt(9, 0, 0, 123_456_700)
                .unwrap()
                .and_utc()
                .timestamp_millis()
        );
    }

    #[test]
    fn real_linux_filename_timestamp_is_used_when_creation_is_1601() {
        let listing = Listing {
            files: vec![Listed {
                path: "D:\\Audit\\a_GUID_0_134426548944910000.sqlaudit".into(),
                facts: facts_with(100, "1601-01-01T00:00:00", "2026-12-25T07:00:00"),
            }],
            ..Default::default()
        };
        let expected = NaiveDate::from_ymd_opt(2026, 12, 25)
            .unwrap()
            .and_hms_milli_opt(6, 48, 14, 491)
            .unwrap()
            .and_utc()
            .timestamp_millis();
        assert_eq!(coverage_of(&listing).oldest_file_unix_ms, expected);
    }

    #[test]
    fn oldest_linux_filename_timestamp_wins_in_any_listing_order() {
        let listing = Listing {
            files: vec![
                Listed {
                    path: "D:\\Audit\\b_GUID_0_134426549444910000.sqlaudit".into(),
                    facts: facts_with(100, "1601-01-01T00:00:00", "2026-12-25T08:00:00"),
                },
                Listed {
                    path: "D:\\Audit\\a_GUID_0_134426548944910000.sqlaudit".into(),
                    facts: facts_with(100, "1601-01-01T00:00:00", "2026-12-25T09:00:00"),
                },
            ],
            ..Default::default()
        };
        let expected = NaiveDate::from_ymd_opt(2026, 12, 25)
            .unwrap()
            .and_hms_milli_opt(6, 48, 14, 491)
            .unwrap()
            .and_utc()
            .timestamp_millis();
        assert_eq!(coverage_of(&listing).oldest_file_unix_ms, expected);
    }

    #[test]
    fn unparsable_or_out_of_range_filename_falls_back_to_last_write_time() {
        for path in [
            "D:\\Audit\\a_GUID_0_notdigits.sqlaudit",
            "D:\\Audit\\a_GUID_0_1.sqlaudit",
            "D:\\Audit\\no_suffix",
        ] {
            let listing = Listing {
                files: vec![Listed {
                    path: path.into(),
                    facts: facts_with(100, "1601-01-01T00:00:00", "2024-03-01T10:00:00"),
                }],
                ..Default::default()
            };
            assert_eq!(
                coverage_of(&listing).oldest_file_unix_ms,
                ms(2024, 3, 1, 10, 0, 0),
                "{path}"
            );
        }
    }

    #[test]
    fn no_usable_creation_or_write_time_reports_zero() {
        let listing = Listing {
            files: vec![
                Listed {
                    path: "placeholder.sqlaudit".into(),
                    facts: facts_with(100, "1601-01-01T00:00:00", "1601-01-01T00:00:00"),
                },
                Listed {
                    path: "empty-times.sqlaudit".into(),
                    facts: facts_with(50, "", "not a time"),
                },
            ],
            ..Default::default()
        };
        let coverage = coverage_of(&listing);
        assert_eq!(coverage.audit_files, 2);
        assert_eq!(coverage.total_file_bytes, 150);
        assert_eq!(coverage.oldest_file_unix_ms, 0);
    }
}
