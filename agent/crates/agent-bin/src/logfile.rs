//! Size-capped log file for the Windows service (no console there). When the file would
//! exceed the cap it is renamed to `<name>.1` (replacing the previous one) and a fresh
//! file starts, so the log never grows past roughly twice the cap.

// Only the Windows service logs to a file; the module is built everywhere so its tests run on
// Linux too, where nothing but the tests uses it.
#![cfg_attr(not(windows), allow(dead_code))]
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Cap of `agent.log` before it rotates.
pub const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

pub struct SizeCappedLog {
    path: PathBuf,
    max_bytes: u64,
    file: File,
    written: u64,
}

impl SizeCappedLog {
    /// Opens `path` for append, creating its directory.
    pub fn open(path: &Path, max_bytes: u64) -> io::Result<Self> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        let written = file.metadata()?.len();
        Ok(Self {
            path: path.to_path_buf(),
            max_bytes,
            file,
            written,
        })
    }

    /// A writer factory for `tracing_subscriber`.
    pub fn into_writer(self) -> Mutex<Self> {
        Mutex::new(self)
    }

    fn rotate(&mut self) -> io::Result<()> {
        self.file.flush()?;
        let mut old = self.path.clone().into_os_string();
        old.push(".1");
        fs::rename(&self.path, PathBuf::from(old))?;
        self.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        self.written = 0;
        Ok(())
    }
}

impl Write for SizeCappedLog {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.written > 0 && self.written + buf.len() as u64 > self.max_bytes {
            self.rotate()?;
        }
        let n = self.file.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_to_dot_one_when_the_cap_is_reached() {
        let dir = tempfile_dir("rotate");
        let path = dir.join("logs").join("agent.log");
        let mut log = SizeCappedLog::open(&path, 10).unwrap();
        log.write_all(b"123456").unwrap();
        log.write_all(b"abcdef").unwrap();
        log.flush().unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"abcdef");
        assert_eq!(
            fs::read(dir.join("logs").join("agent.log.1")).unwrap(),
            b"123456"
        );
        log.write_all(b"ghijkl").unwrap();
        log.flush().unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"ghijkl");
        assert_eq!(
            fs::read(dir.join("logs").join("agent.log.1")).unwrap(),
            b"abcdef"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn appends_to_an_existing_file_and_counts_its_size() {
        let dir = tempfile_dir("append");
        let path = dir.join("agent.log");
        fs::write(&path, b"12345678").unwrap();
        let mut log = SizeCappedLog::open(&path, 10).unwrap();
        log.write_all(b"abc").unwrap();
        log.flush().unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"abc");
        assert_eq!(fs::read(dir.join("agent.log.1")).unwrap(), b"12345678");
        fs::remove_dir_all(dir).unwrap();
    }

    fn tempfile_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("agent-bin-log-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}
