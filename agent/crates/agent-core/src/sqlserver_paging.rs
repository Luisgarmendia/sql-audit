//! Reading the audit files page by page without losing a row.
//!
//! `sys.fn_get_audit_file(pattern, file, offset)` returns only the records AFTER
//! the block at `offset`, and many records share one offset. So the start passed
//! to it is never a block that may still owe rows: it is one followed by another
//! block, all of whose rows were delivered. The rows after it that were already
//! delivered are recognised by their content and skipped.

use crate::audit_health::parse_error_code;
use crate::pb::{AuditEvent, Category, ExclusionRule};
use crate::sqlserver_cursor::{file_key, Block, Cursor, Position};
use crate::sqlserver_map::{category_selected, classify, normalize, AuditRow};
use std::collections::HashMap;
use std::time::Duration;
use tiberius::ColumnData;

/// The columns that say where a row is.
pub(crate) const POSITION_COLUMNS: [&str; 4] = [
    "event_time",
    "file_name",
    "audit_file_offset",
    "sequence_number",
];

/// Failures of the same read, each on a new connection, before a row is blamed.
const FAILURES_BEFORE_BLAME: u32 = 3;

/// The values of one row by column.
pub(crate) type Cells = Vec<(&'static str, ColumnData<'static>)>;

/// Why a read failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReadError {
    /// Connection, login, permission or server errors: nothing to do but retry.
    Retry(String),
    /// The answer could not be decoded; it may be the connection or one row.
    Decode(String),
}

impl ReadError {
    pub(crate) fn message(self) -> String {
        match self {
            Self::Retry(message) | Self::Decode(message) => message,
        }
    }
}

/// The audit files as SQL Server serves them.
pub(crate) trait Records {
    /// Rows after the cursor's resume block (and floor) in position order:
    /// `take` rows after skipping `skip`, with every column or only `column`.
    async fn read(
        &mut self,
        at: &Cursor,
        skip: usize,
        take: usize,
        column: Option<&'static str>,
    ) -> Result<Vec<Cells>, ReadError>;

    /// The two newest blocks after the cursor's resume block and how many
    /// records each holds.
    async fn newest(&mut self, at: &Cursor) -> Result<Vec<(Block, i64)>, ReadError>;

    /// Every column a full read returns.
    fn columns(&self) -> Vec<&'static str>;

    /// Drops the connection: the next read opens a new one.
    fn reconnect(&mut self);
}

/// SQL Server errors that say a statement is too much for it.
const TOO_COMPLEX: &[i32] = &[191, 701, 8003, 8621, 8623, 8631, 8632];

/// The error number or timeout of a page query that fewer rules may avoid.
pub(crate) fn rules_limit(message: &str) -> Option<String> {
    match parse_error_code(message) {
        Some(code) if TOO_COMPLEX.contains(&code) => Some(format!("error {code}")),
        _ => (message == "query timed out").then(|| message.to_string()),
    }
}

/// First wait before retrying the full exclusion rule set after degrading.
const RETRY_INITIAL: Duration = Duration::from_secs(10 * 60);
/// Largest wait between full-rule retries after repeated failures.
const RETRY_MAX: Duration = Duration::from_secs(60 * 60);

/// How many of the exclusion rules SQL Server runs. Rules it cannot run must not
/// stop the reading: their events are delivered instead.
#[derive(Debug, Default)]
pub(crate) struct RuleFit {
    /// The rules this was measured on; others are tried whole again.
    rules: Vec<ExclusionRule>,
    kept: usize,
    cause: Option<String>,
    /// When the full rule set is to be tried again while degraded.
    retry_at: Option<tokio::time::Instant>,
    /// Delay scheduled for the next retry (doubles on failure up to RETRY_MAX).
    retry_in: Duration,
}

fn describe_wait(wait: Duration) -> String {
    let secs = wait.as_secs();
    if secs >= 60 {
        let mins = secs.div_ceil(60);
        if mins == 1 {
            "1 minute".to_string()
        } else {
            format!("{mins} minutes")
        }
    } else if secs == 1 {
        "1 second".to_string()
    } else {
        format!("{secs} seconds")
    }
}

impl RuleFit {
    pub(crate) fn follow(&mut self, rules: &[ExclusionRule]) {
        if self.rules != rules {
            self.rules = rules.to_vec();
            self.kept = rules.len();
            self.cause = None;
            self.retry_at = None;
            self.retry_in = RETRY_INITIAL;
        }
    }

    fn retry_due(&self) -> bool {
        self.cause.is_some()
            && self
                .retry_at
                .is_some_and(|at| tokio::time::Instant::now() >= at)
    }

    fn schedule_initial(&mut self) {
        self.retry_in = RETRY_INITIAL;
        self.retry_at = Some(tokio::time::Instant::now() + self.retry_in);
    }

    fn schedule_next(&mut self) {
        self.retry_in = self.retry_in.saturating_mul(2).min(RETRY_MAX);
        self.retry_at = Some(tokio::time::Instant::now() + self.retry_in);
    }

    /// What to say while some rules are not applied.
    pub(crate) fn degraded(&self) -> Option<String> {
        self.cause.as_ref().map(|cause| {
            let wait = self
                .retry_at
                .map(|at| at.saturating_duration_since(tokio::time::Instant::now()))
                .unwrap_or_default();
            format!(
                "SQL Server cannot run the exclusion rules ({cause}): {} of {} apply; events the \
                 others exclude are delivered; retrying all rules in {}",
                self.kept,
                self.rules.len(),
                describe_wait(wait)
            )
        })
    }
}

/// A page query with the given rules in its WHERE.
pub(crate) trait RuledRead {
    async fn rows(&mut self, rules: &[ExclusionRule]) -> Result<Vec<Cells>, ReadError>;
}

/// Runs a page query with as many of `rules` as SQL Server takes: half as many
/// after each rejection, none after a timeout. The number is remembered only when
/// the query works with it, so a failure that is not the rules' drops none.
///
/// Fewer rules give more rows, so `skip` counts differently: a query that is not
/// the `first` of its page fails after lowering the number, to read the page again.
pub(crate) async fn read_fitting(
    fit: &mut RuleFit,
    read: &mut impl RuledRead,
    rules: &[ExclusionRule],
    first: bool,
) -> Result<Vec<Cells>, ReadError> {
    fit.follow(rules);
    let retrying = fit.retry_due();
    let mut kept = if retrying { rules.len() } else { fit.kept };
    let mut cause = if retrying { None } else { fit.cause.clone() };
    loop {
        match read.rows(&rules[..kept]).await {
            Ok(rows) => {
                if retrying && kept == rules.len() {
                    fit.kept = kept;
                    fit.cause = None;
                    fit.retry_at = None;
                    fit.retry_in = RETRY_INITIAL;
                    return Ok(rows);
                }
                let changed = kept != fit.kept || cause != fit.cause || retrying;
                if changed {
                    fit.kept = kept;
                    fit.cause = cause.clone();
                    if kept < rules.len() {
                        if retrying {
                            fit.schedule_next();
                        } else if fit.retry_at.is_none() {
                            fit.schedule_initial();
                        }
                    } else {
                        fit.cause = None;
                        fit.retry_at = None;
                        fit.retry_in = RETRY_INITIAL;
                    }
                    if !first {
                        return Err(ReadError::Retry(
                            "fewer exclusion rules applied; reading the page again".into(),
                        ));
                    }
                }
                return Ok(rows);
            }
            Err(ReadError::Retry(message)) if kept > 0 => {
                let Some(limit) = rules_limit(&message) else {
                    if retrying {
                        fit.schedule_next();
                    }
                    return Err(ReadError::Retry(message));
                };
                kept = if limit.starts_with("error") {
                    kept / 2
                } else {
                    0
                };
                cause = Some(limit);
            }
            Err(error) => {
                if retrying {
                    fit.schedule_next();
                }
                return Err(error);
            }
        }
    }
}

/// Rows of one poll.
#[derive(Debug, Default)]
pub(crate) struct Page {
    pub rows: Vec<AuditRow>,
    /// The two newest blocks seen right before the rows were read.
    pub newest: Vec<Block>,
    /// More rows may follow: the page reached the limit it was read with.
    pub full: bool,
}

/// The block of a row, unless a column that places it could not be read.
fn block_of(row: &AuditRow) -> Option<Block> {
    let placed = !row
        .unreadable
        .iter()
        .any(|c| *c == "record" || POSITION_COLUMNS.contains(c));
    placed.then(|| Block {
        file: row.file_name.clone().unwrap_or_default(),
        offset: row.audit_file_offset,
    })
}

/// What tells a delivered row apart from the others of its block. Stored in the
/// cursor file, so it only uses values, never a type's layout.
fn fingerprint(row: &AuditRow) -> u64 {
    let text = [
        row.event_time.format("%Y%m%d%H%M%S%.9f").to_string(),
        row.sequence_number.to_string(),
        row.audit_file_offset.to_string(),
        format!("{:?}", row.session_id),
        format!("{:?}", row.transaction_id),
        format!("{:?}", row.action_id),
        format!("{:?}", row.class_type),
        row.succeeded.to_string(),
        format!("{:?}", row.server_principal_name),
        format!("{:?}", row.database_name),
        format!("{:?}", row.schema_name),
        format!("{:?}", row.object_name),
        format!("{:?}", row.client_ip),
        format!("{:?}", row.statement),
    ]
    .join("\u{1f}");
    // FNV-1a, 64 bits.
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Position order of blocks: the files by creation, then the offset.
fn order(block: &Block) -> (i64, &str, i64) {
    (file_key(&block.file), block.file.as_str(), block.offset)
}

/// Normalizes the rows of `page` that were not delivered yet and moves the cursor.
/// Rows outside `categories` (empty = all) are skipped but count as delivered;
/// only emitted events consume a sequence number.
///
/// The resume block only advances to a block that is followed by another one in
/// what was read, so it was complete: the last block stays open, is read again
/// and its delivered rows are recognised.
pub(crate) fn settle(
    cursor: &Cursor,
    page: &Page,
    instance_id: &str,
    categories: &[Category],
) -> (Cursor, Vec<AuditEvent>) {
    let mut next = cursor.clone();
    let mut known: HashMap<u64, usize> = HashMap::new();
    for print in &cursor.done {
        *known.entry(*print).or_default() += 1;
    }
    let mut events = Vec::new();
    // The block, fingerprint and novelty of every row; a row without a readable
    // position counts as part of the block before it.
    let mut rows = Vec::with_capacity(page.rows.len());
    let mut block: Option<Block> = None;
    let mut time = cursor.last.as_ref().map(|p| p.event_time);
    for row in &page.rows {
        let print = fingerprint(row);
        let delivered = known.get_mut(&print).is_some_and(|n| {
            let found = *n > 0;
            *n = n.saturating_sub(1);
            found
        });
        let placed = block_of(row);
        if placed.is_some() {
            block.clone_from(&placed);
        }
        rows.push((block.clone(), print, delivered));
        let timeless = row.unreadable.contains(&"event_time") || row.unreadable.contains(&"record");
        if !timeless {
            time = Some(row.event_time);
        }
        if delivered {
            continue;
        }
        let (category, _) = classify(row.action_id.as_deref(), row.class_type.as_deref());
        // An unreadable row is never filtered out: what it was is not known.
        if !row.unreadable.is_empty() || category_selected(categories, category) {
            next.sequence += 1;
            let mut timed;
            let mut row = row;
            if timeless {
                timed = row.clone();
                timed.event_time = time.unwrap_or_default();
                row = &timed;
            }
            if !row.unreadable.is_empty() {
                tracing::warn!(
                    instance_id,
                    file = row.file_name.as_deref().unwrap_or(""),
                    offset = row.audit_file_offset,
                    columns = %row.unreadable.join(", "),
                    "audit record not read in full; sent marked as unreadable"
                );
            }
            let mut event = normalize(row, instance_id, next.sequence);
            event.recovered = cursor.recovering;
            events.push(event);
        }
        if let Some(block) = placed {
            next.last = Some(Position {
                event_time: row.event_time,
                file_name: block.file,
                offset: block.offset,
                row_seq: row.sequence_number,
            });
        }
    }

    // A full page may hide matching rows beyond it: only its own blocks count.
    // Otherwise every matching row up to the newest block was read.
    let mut blocks: Vec<&Block> = rows.iter().filter_map(|(b, _, _)| b.as_ref()).collect();
    if !page.full {
        blocks.extend(&page.newest);
    }
    blocks.sort_by(|a, b| order(a).cmp(&order(b)));
    blocks.dedup();
    let complete = blocks
        .len()
        .checked_sub(2)
        .map(|i| blocks[i])
        .filter(|b| cursor.resume.as_ref().map_or(true, |r| order(b) > order(r)));
    match complete {
        Some(resume) => {
            next.done = rows
                .iter()
                .filter(|(b, _, _)| b.as_ref().map_or(true, |b| order(b) > order(resume)))
                .map(|(_, print, _)| *print)
                .collect();
            next.resume = Some(resume.clone());
        }
        None => next.done.extend(
            rows.iter()
                .filter(|(_, _, delivered)| !delivered)
                .map(|(_, print, _)| *print),
        ),
    }
    (next, events)
}

/// Reads pages, and finds its way past a row that cannot be decoded.
#[derive(Debug, Default)]
pub(crate) struct Pager {
    /// Consecutive polls whose read could not be decoded.
    failures: u32,
    /// Rows (counted from the resume block) confirmed as undecodable, so they
    /// are read column by column; forgotten when the resume block moves.
    bad: Vec<usize>,
    bad_after: Option<Block>,
    /// The cursor and newest blocks of a read that found nothing new.
    quiet: Option<(Cursor, Vec<(Block, i64)>)>,
}

impl Pager {
    /// The next page after `cursor`: at most `batch` rows not yet delivered.
    ///
    /// A read that cannot be decoded is retried like a lost connection. Only when
    /// it keeps failing, always on the same row, while other rows read, is that
    /// row read column by column.
    pub(crate) async fn page(
        &mut self,
        records: &mut impl Records,
        cursor: &Cursor,
        batch: usize,
    ) -> Result<Page, String> {
        if self.bad_after != cursor.resume {
            self.bad.clear();
            self.bad_after.clone_from(&cursor.resume);
        }
        let take = cursor.done.len() + batch.max(1);
        let newest = records.newest(cursor).await.map_err(|e| {
            records.reconnect();
            e.message()
        })?;
        // The same blocks holding the same records as when nothing was new:
        // there is nothing to read.
        if self
            .quiet
            .as_ref()
            .is_some_and(|(at, blocks)| at == cursor && *blocks == newest)
        {
            return Ok(Page {
                rows: Vec::new(),
                newest: newest.into_iter().map(|(block, _)| block).collect(),
                full: false,
            });
        }
        let rows = loop {
            match self.read_around_bad(records, cursor, take).await {
                Ok(rows) => break rows,
                Err((from, to, error)) => {
                    records.reconnect();
                    let ReadError::Decode(message) = error else {
                        return Err(error.message());
                    };
                    self.failures += 1;
                    if self.failures < FAILURES_BEFORE_BLAME {
                        return Err(message);
                    }
                    match blame(records, cursor, from, to).await {
                        Some(row) => {
                            self.bad.push(row);
                            self.bad.sort_unstable();
                        }
                        None => return Err(message),
                    }
                }
            }
        };
        self.failures = 0;
        if let Some(column) = mismatched(&rows) {
            return Err(format!(
                "column {column} of sys.fn_get_audit_file cannot be read on this server; \
                 reading is stopped so that nothing is lost"
            ));
        }
        let full = rows.len() >= take;
        self.quiet = (!full && delivered(cursor, &rows)).then(|| (cursor.clone(), newest.clone()));
        let newest = newest.into_iter().map(|(block, _)| block).collect();
        Ok(Page { rows, newest, full })
    }

    /// Rows `0..take`, the confirmed bad ones column by column. An error carries
    /// the range whose read failed.
    async fn read_around_bad(
        &self,
        records: &mut impl Records,
        cursor: &Cursor,
        take: usize,
    ) -> Result<Vec<AuditRow>, (usize, usize, ReadError)> {
        let mut rows = Vec::new();
        let mut from = 0;
        let ends = self.bad.iter().copied().filter(|bad| *bad < take);
        for end in ends.chain([take]) {
            if end > from {
                let cells = records
                    .read(cursor, from, end - from, None)
                    .await
                    .map_err(|e| (from, end, e))?;
                let short = cells.len() < end - from;
                rows.extend(cells.iter().map(row_of));
                if short {
                    return Ok(rows);
                }
            }
            if end < take {
                let row = column_by_column(records, cursor, end)
                    .await
                    .map_err(|e| (end, end + 1, e))?;
                rows.extend(row);
            }
            from = end + 1;
        }
        Ok(rows)
    }
}

/// Whether `skip..skip + take` fails to decode on a new connection.
async fn fails(
    records: &mut impl Records,
    cursor: &Cursor,
    skip: usize,
    take: usize,
) -> Option<bool> {
    records.reconnect();
    match records.read(cursor, skip, take, None).await {
        Ok(_) => Some(false),
        Err(ReadError::Decode(_)) => {
            records.reconnect();
            Some(true)
        }
        Err(ReadError::Retry(_)) => {
            records.reconnect();
            None
        }
    }
}

/// How far from a failing row another readable one is looked for.
const NEIGHBOURS: usize = 16;

/// Whether another row reads on a new connection: a failure seen around it is
/// then about what was asked for, not about the connection. When there is no
/// other row at all, the block list answering is what is left to tell.
async fn others_read(records: &mut impl Records, cursor: &Cursor, row: usize) -> bool {
    let mut any_other = false;
    for distance in 1..=NEIGHBOURS {
        for neighbour in [row.checked_sub(distance), row.checked_add(distance)]
            .into_iter()
            .flatten()
        {
            records.reconnect();
            let read = records.read(cursor, neighbour, 1, None).await;
            records.reconnect();
            match read {
                Ok(rows) if rows.is_empty() => {}
                Ok(_) => return true,
                Err(_) => any_other = true,
            }
        }
    }
    if any_other {
        return false;
    }
    let answers = records.newest(cursor).await.is_ok();
    records.reconnect();
    answers
}

/// The row of `from..to` that makes the read fail: it keeps failing alone, each
/// time with another row reading in between. `None` when the failure does not
/// behave like one row.
async fn blame(
    records: &mut impl Records,
    cursor: &Cursor,
    mut from: usize,
    mut to: usize,
) -> Option<usize> {
    while to - from > 1 {
        let middle = from + (to - from) / 2;
        if fails(records, cursor, from, middle - from).await? {
            to = middle;
        } else {
            from = middle;
        }
    }
    for _ in 0..FAILURES_BEFORE_BLAME {
        if !others_read(records, cursor, from).await || !fails(records, cursor, from, 1).await? {
            return None;
        }
    }
    others_read(records, cursor, from).await.then_some(from)
}

/// Reads one row a column at a time: what cannot be decoded is listed in
/// `unreadable`, everything else is kept. A row that reads whole after all is
/// returned whole. `None` when there is no such row; an error when the failures
/// do not repeat, so that the poll is tried again rather than guessing.
async fn column_by_column(
    records: &mut impl Records,
    cursor: &Cursor,
    row: usize,
) -> Result<Option<AuditRow>, ReadError> {
    match records.read(cursor, row, 1, None).await {
        Ok(found) => return Ok(found.first().map(row_of)),
        Err(ReadError::Decode(_)) => records.reconnect(),
        Err(error) => return Err(error),
    }
    let columns = records.columns();
    let (mut cells, mut failed) = (Cells::new(), Vec::new());
    for column in &columns {
        match records.read(cursor, row, 1, Some(column)).await {
            Ok(found) => match found.into_iter().next() {
                Some(found) => cells.extend(found),
                None => return Ok(None),
            },
            Err(ReadError::Decode(message)) => {
                let repeats = others_read(records, cursor, row).await
                    && matches!(
                        records.read(cursor, row, 1, Some(column)).await,
                        Err(ReadError::Decode(_))
                    )
                    && others_read(records, cursor, row).await;
                if !repeats {
                    return Err(ReadError::Decode(message));
                }
                failed.push(*column);
            }
            Err(error) => return Err(error),
        }
    }
    let nothing = failed.len() == columns.len();
    let mut read = row_of(&cells);
    read.unreadable.retain(|c| !failed.contains(c));
    read.unreadable.extend(failed);
    if nothing {
        read.unreadable = vec!["record"];
    }
    Ok(Some(read))
}

/// A column that cannot be converted on any row of the page: not a bad row but
/// a server that answers differently.
fn mismatched(rows: &[AuditRow]) -> Option<&'static str> {
    let (first, rest) = rows.split_first()?;
    if rest.is_empty() {
        return None;
    }
    first
        .unreadable
        .iter()
        .copied()
        .find(|c| *c != "record" && rest.iter().all(|r| r.unreadable.contains(c)))
}

/// Whether every row was already delivered.
fn delivered(cursor: &Cursor, rows: &[AuditRow]) -> bool {
    let mut known = cursor.done.clone();
    rows.iter().all(|row| {
        let print = fingerprint(row);
        known
            .iter()
            .position(|k| *k == print)
            .map(|i| known.swap_remove(i))
            .is_some()
    })
}

/// The row of `cells`.
fn row_of(cells: &Cells) -> AuditRow {
    crate::sqlserver::read_row(|name| cells.iter().find(|(n, _)| *n == name).map(|(_, d)| d))
}

#[cfg(test)]
#[path = "sqlserver_paging_tests.rs"]
mod tests;
