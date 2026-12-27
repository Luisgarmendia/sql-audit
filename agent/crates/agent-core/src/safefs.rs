//! Safe state-file writes and agent data-directory validation (S6).
//!
//! Temporary files are created exclusively with a random suffix, never follow
//! links (`O_NOFOLLOW` on Unix, reparse-point check on Windows), are fsynced,
//! and replace the destination with one atomic rename.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const TEMP_ATTEMPTS: u32 = 16;

#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

fn random_suffix() -> io::Result<[u8; 8]> {
    let rng = ring::rand::SystemRandom::new();
    let mut bytes = [0u8; 8];
    ring::rand::SecureRandom::fill(&rng, &mut bytes)
        .map_err(|_| io::Error::other("secure random generator unavailable"))?;
    Ok(bytes)
}

fn temp_path(target: &Path) -> io::Result<PathBuf> {
    let name = target.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} has no file name", target.display()),
        )
    })?;
    let bytes = random_suffix()?;
    let suffix: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let mut file_name = name.to_os_string();
    file_name.push(format!(".tmp-{}-{suffix}", std::process::id()));
    let mut path = target.to_path_buf();
    path.set_file_name(file_name);
    Ok(path)
}

#[cfg(unix)]
fn nofollow_flag() -> i32 {
    #[cfg(target_os = "linux")]
    {
        0o400000
    }
    #[cfg(any(
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    {
        0x0100
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    )))]
    {
        0
    }
}

#[cfg(windows)]
fn is_reparse(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_type().is_symlink() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

fn open_new_nofollow(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    if let Ok(meta) = fs::symlink_metadata(path) {
        if is_reparse(&meta) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "{} is a reparse point; refusing to follow it",
                    path.display()
                ),
            ));
        }
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, nofollow_flag());
    let file = options.open(path)?;
    #[cfg(windows)]
    if is_reparse(&file.metadata()?) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "{} is a reparse point; refusing to follow it",
                path.display()
            ),
        ));
    }
    Ok(file)
}

/// Creates a new temp file beside `target` with a random suffix and no link
/// following. Fails if the name already exists.
pub(crate) fn create_temp_sibling(target: &Path) -> io::Result<(PathBuf, File)> {
    let mut last_error = None;
    for _ in 0..TEMP_ATTEMPTS {
        let tmp = temp_path(target)?;
        match open_new_nofollow(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => last_error = Some(error),
            Err(error) => return Err(error),
        }
    }
    Err(last_error.unwrap_or_else(|| {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "could not create a fresh temp file beside {}",
                target.display()
            ),
        )
    }))
}

#[cfg(unix)]
fn sync_parent(path: &Path) {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        if let Ok(handle) = File::open(dir) {
            let _ = handle.sync_all();
        }
    }
}

#[cfg(not(unix))]
fn sync_parent(_path: &Path) {}

/// Writes `path` atomically through a new temp file and `write` closure. The
/// temp file is fsynced before the rename and removed on any failure.
pub(crate) fn write_atomic_with<F>(path: &Path, write: F) -> io::Result<()>
where
    F: FnOnce(&mut File) -> io::Result<()>,
{
    let (tmp, mut file) = create_temp_sibling(path)?;
    let written = (|| {
        write(&mut file)?;
        file.sync_all()
    })();
    drop(file);
    if let Err(error) = written {
        let _ = fs::remove_file(&tmp);
        return Err(error);
    }
    if let Err(error) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(error);
    }
    sync_parent(path);
    Ok(())
}

/// Replaces `path` with `data` durably and atomically without following links
/// at the temp file or destination.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    write_atomic_with(path, |file| file.write_all(data))
}

/// Rejects a data directory owned or writable by another principal on Unix.
/// A directory that does not exist yet is left for the caller's open/create
/// path to report. On Windows the ACL check is done by `agent-bin` with
/// `winacl`; here a reparse-point or non-directory is still refused.
pub fn validate_private_dir(dir: &Path) -> io::Result<()> {
    let meta = match fs::symlink_metadata(dir) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if meta.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} is a link, not a data directory", dir.display()),
        ));
    }
    if !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a directory", dir.display()),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let mode = meta.mode() & 0o777;
        if mode & 0o022 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "{} is writable by another principal (mode {mode:04o}); restrict it to the agent account",
                    dir.display()
                ),
            ));
        }
        if let Ok(self_dir) = fs::metadata("/proc/self") {
            if meta.uid() != self_dir.uid() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!(
                        "{} is owned by uid {}, not the agent uid {}",
                        dir.display(),
                        meta.uid(),
                        self_dir.uid()
                    ),
                ));
            }
        }
    }
    #[cfg(windows)]
    if is_reparse(&meta) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} is a reparse point, not a data directory", dir.display()),
        ));
    }
    Ok(())
}
