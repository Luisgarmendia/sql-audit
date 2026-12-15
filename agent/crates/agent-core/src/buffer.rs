//! Bounded, durable, FIFO on-disk event buffer (S8).
//!
//! # Format
//! A single file of records: `u32` little-endian length, then the protobuf-encoded
//! [`AuditEvent`]. Appends are fsynced before returning. A record torn by a crash
//! (header or body cut short) can only be at the tail and is truncated on open.
//! `ack` rewrites the remainder to a temp file and atomically renames it over the
//! buffer, so a crash leaves either the old or the new state, never a mix.
//!
//! # Overflow policy: backpressure, never silent loss
//! Capacity is a byte budget for the live (unacked) data. An append that would exceed
//! it is rejected whole with [`BufferError::Full`] and nothing is written or dropped;
//! the caller (the pipeline) must hold the batch and retry after an ack frees room.
//! A single batch larger than the whole capacity is [`BufferError::TooLarge`].

use crate::pb::AuditEvent;
use prost::Message;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

const HEADER_LEN: u64 = 4;

/// Buffer failures.
#[derive(Debug, thiserror::Error)]
pub enum BufferError {
    /// Filesystem error.
    #[error("buffer I/O error: {0}")]
    Io(#[from] io::Error),
    /// A stored record could not be decoded.
    #[error("buffer record is corrupt: {0}")]
    Corrupt(String),
    /// The batch does not fit right now; retry after acking (backpressure).
    #[error("buffer full: need {needed} bytes, {available} available")]
    Full { needed: u64, available: u64 },
    /// The batch can never fit, even in an empty buffer.
    #[error("batch of {needed} bytes exceeds buffer capacity of {capacity} bytes")]
    TooLarge { needed: u64, capacity: u64 },
    /// `ack` asked to remove more events than are buffered.
    #[error("cannot ack {requested} events, only {buffered} buffered")]
    AckBeyondLen { requested: usize, buffered: usize },
    /// The blocking task running a buffer operation failed.
    #[error("buffer task failed: {0}")]
    Task(String),
}

/// Durable FIFO buffer of audit events.
#[derive(Debug)]
pub struct DiskBuffer {
    path: PathBuf,
    max_bytes: u64,
    count: usize,
    used: u64,
}

impl DiskBuffer {
    /// Opens (creating if needed) the buffer at `path`, recovering unacked events and
    /// discarding a torn tail record left by a crash.
    pub fn open(path: impl Into<PathBuf>, max_bytes: u64) -> Result<Self, BufferError> {
        let path = path.into();
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let file_len = file.metadata()?.len();
        drop(file);

        let mut reader = BufReader::new(File::open(&path)?);
        let (mut count, mut offset) = (0usize, 0u64);
        while let Some(len) = read_header(&mut reader)? {
            let end = offset + HEADER_LEN + u64::from(len);
            if end > file_len {
                break;
            }
            reader.seek_relative(i64::from(len))?;
            offset = end;
            count += 1;
        }
        drop(reader);
        if offset < file_len {
            tracing::warn!(
                discarded_bytes = file_len - offset,
                "discarding torn tail record in buffer"
            );
            let f = OpenOptions::new().write(true).open(&path)?;
            f.set_len(offset)?;
            f.sync_all()?;
        }
        Ok(Self {
            path,
            max_bytes,
            count,
            used: offset,
        })
    }

    /// Number of buffered (unacked) events.
    pub fn len(&self) -> usize {
        self.count
    }

    /// True when no events are buffered.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Bytes currently used on disk by live events.
    pub fn used_bytes(&self) -> u64 {
        self.used
    }

    /// Durably appends the batch atomically: all of it or (on error) none of it.
    pub fn append(&mut self, events: &[AuditEvent]) -> Result<(), BufferError> {
        if events.is_empty() {
            return Ok(());
        }
        let mut data = Vec::new();
        for ev in events {
            let body = ev.encode_to_vec();
            let len = u32::try_from(body.len())
                .map_err(|_| BufferError::Corrupt("event larger than 4 GiB".into()))?;
            data.extend_from_slice(&len.to_le_bytes());
            data.extend_from_slice(&body);
        }
        let needed = data.len() as u64;
        if needed > self.max_bytes {
            return Err(BufferError::TooLarge {
                needed,
                capacity: self.max_bytes,
            });
        }
        let available = self.max_bytes - self.used;
        if needed > available {
            return Err(BufferError::Full { needed, available });
        }
        let mut file = OpenOptions::new().append(true).open(&self.path)?;
        let written = file.write_all(&data).and_then(|()| file.sync_data());
        if let Err(e) = written {
            // Best effort: do not leave a partial batch behind.
            let _ = file.set_len(self.used);
            return Err(e.into());
        }
        self.used += needed;
        self.count += events.len();
        Ok(())
    }

    /// Returns up to `max` oldest events without removing them.
    pub fn peek(&self, max: usize) -> Result<Vec<AuditEvent>, BufferError> {
        let mut reader = BufReader::new(File::open(&self.path)?);
        let mut out = Vec::new();
        while out.len() < max.min(self.count) {
            let Some(len) = read_header(&mut reader)? else {
                break;
            };
            let mut body = vec![0u8; len as usize];
            reader.read_exact(&mut body)?;
            out.push(
                AuditEvent::decode(body.as_slice())
                    .map_err(|e| BufferError::Corrupt(e.to_string()))?,
            );
        }
        Ok(out)
    }

    /// Removes the `n` oldest events (confirmed accepted by the server).
    pub fn ack(&mut self, n: usize) -> Result<(), BufferError> {
        if n > self.count {
            return Err(BufferError::AckBeyondLen {
                requested: n,
                buffered: self.count,
            });
        }
        if n == 0 {
            return Ok(());
        }
        if n == self.count {
            let f = OpenOptions::new().write(true).open(&self.path)?;
            f.set_len(0)?;
            f.sync_all()?;
            self.count = 0;
            self.used = 0;
            return Ok(());
        }
        let mut src = File::open(&self.path)?;
        let mut skipped = 0u64;
        {
            let mut reader = BufReader::new(&mut src);
            for _ in 0..n {
                let len = read_header(&mut reader)?
                    .ok_or_else(|| BufferError::Corrupt("missing record".into()))?;
                reader.seek_relative(i64::from(len))?;
                skipped += HEADER_LEN + u64::from(len);
            }
        }
        src.seek(SeekFrom::Start(skipped))?;
        let tmp = self.path.with_extension("tmp");
        let mut dst = File::create(&tmp)?;
        io::copy(&mut src, &mut dst)?;
        dst.sync_all()?;
        drop(dst);
        fs::rename(&tmp, &self.path)?;
        self.count -= n;
        self.used -= skipped;
        Ok(())
    }
}

/// Reads a record header; `None` at a clean or truncated end of file.
fn read_header(reader: &mut impl Read) -> Result<Option<u32>, BufferError> {
    let mut hdr = [0u8; 4];
    match reader.read_exact(&mut hdr) {
        Ok(()) => Ok(Some(u32::from_le_bytes(hdr))),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Cloneable async handle over a [`DiskBuffer`]; file I/O runs on blocking threads.
#[derive(Debug, Clone)]
pub struct AsyncBuffer {
    inner: Arc<Mutex<DiskBuffer>>,
}

impl AsyncBuffer {
    /// Wraps an opened buffer for shared async use.
    pub fn new(buffer: DiskBuffer) -> Self {
        Self {
            inner: Arc::new(Mutex::new(buffer)),
        }
    }

    async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut DiskBuffer) -> Result<T, BufferError> + Send + 'static,
    ) -> Result<T, BufferError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
            f(&mut guard)
        })
        .await
        .map_err(|e| BufferError::Task(e.to_string()))?
    }

    /// See [`DiskBuffer::append`].
    pub async fn append(&self, events: Vec<AuditEvent>) -> Result<(), BufferError> {
        self.run(move |b| b.append(&events)).await
    }

    /// See [`DiskBuffer::peek`].
    pub async fn peek(&self, max: usize) -> Result<Vec<AuditEvent>, BufferError> {
        self.run(move |b| b.peek(max)).await
    }

    /// See [`DiskBuffer::ack`].
    pub async fn ack(&self, n: usize) -> Result<(), BufferError> {
        self.run(move |b| b.ack(n)).await
    }

    /// See [`DiskBuffer::len`].
    pub async fn len(&self) -> Result<usize, BufferError> {
        self.run(|b| Ok(b.len())).await
    }

    /// True when no events are buffered.
    pub async fn is_empty(&self) -> Result<bool, BufferError> {
        Ok(self.len().await? == 0)
    }
}
