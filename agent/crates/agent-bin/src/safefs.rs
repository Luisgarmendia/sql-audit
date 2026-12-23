//! Reading, as root, files of a folder the service account can write. Nothing is read
//! through a link or from a special file, and programs that take paths get a private copy.

use crate::{config, plan};
use anyhow::{bail, Context, Result};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

fn is_plain(m: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        m.file_type().is_file() && m.nlink() == 1
    }
    #[cfg(not(unix))]
    {
        m.file_type().is_file()
    }
}

#[cfg(unix)]
fn same_file(a: &Metadata, b: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

#[cfg(not(unix))]
fn same_file(_a: &Metadata, _b: &Metadata) -> bool {
    true
}

/// Opens a regular file that is not a link (symbolic or, on unix, hard) nor a device or
/// pipe; the opened file is the very one that was checked.
pub fn open_plain(path: &Path) -> Result<File> {
    let refuse = || {
        format!(
            "{} is not a plain file; refusing to read it",
            path.display()
        )
    };
    let before =
        fs::symlink_metadata(path).with_context(|| format!("reading {}", path.display()))?;
    if !is_plain(&before) {
        bail!(refuse());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    // O_NONBLOCK (the same value on x86_64 and aarch64): a pipe swapped in after the
    // check must not block the open.
    #[cfg(target_os = "linux")]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, 0o4000);
    let file = options
        .open(path)
        .with_context(|| format!("reading {}", path.display()))?;
    let after = file.metadata()?;
    if !is_plain(&after) || !same_file(&before, &after) {
        bail!(refuse());
    }
    Ok(file)
}

pub fn read_plain(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open_plain(path)?
        .read_to_end(&mut bytes)
        .with_context(|| format!("reading {}", path.display()))?;
    Ok(bytes)
}

pub fn read_plain_text(path: &Path) -> Result<String> {
    String::from_utf8(read_plain(path)?)
        .with_context(|| format!("{} is not UTF-8 text", path.display()))
}

/// Writes a new file only the owner can read; fails when the name exists, link or not.
pub fn create_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(path)
        .and_then(|mut f| f.write_all(bytes))
        .with_context(|| format!("writing {}", path.display()))
}

/// Whether someone other than root may replace entries of `dir`. Windows folders are
/// judged by their ACL instead (`winacl`).
pub fn untrusted_dir(dir: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        fs::symlink_metadata(dir).map_or(true, |m| {
            !m.is_dir() || m.uid() != 0 || m.mode() & 0o022 != 0
        })
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        false
    }
}

/// A new temporary directory of this process alone, removed on drop.
pub struct PrivateDir(pub PathBuf);

impl PrivateDir {
    pub fn new() -> Result<Self> {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "sqlaudit-agent-{}-{}-{nanos}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder
            .create(&path)
            .with_context(|| format!("creating {}", path.display()))?;
        Ok(Self(path))
    }
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A verified private copy of an instance's `agent.conf`, TLS files and host key.
pub struct Snapshot {
    #[cfg_attr(not(test), allow(dead_code))]
    pub dir: PathBuf,
    pub conf: PathBuf,
    _guard: PrivateDir,
}

impl Snapshot {
    /// Copies the files `conf` uses. They must be plain files directly in its folder.
    pub fn take(conf: &Path) -> Result<Self> {
        let dir = conf
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let text = read_plain_text(conf)?;
        let (values, _) = config::parse_conf(&text)?;
        let guard = PrivateDir::new()?;
        let copy = |source: &Path, name: &str| -> Result<()> {
            match fs::symlink_metadata(source) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                _ => create_private(&guard.0.join(name), &read_plain(source)?),
            }
        };
        for (key, name) in [
            ("TLS_CERT", plan::CERT_NAME),
            ("TLS_KEY", plan::KEY_NAME),
            ("TLS_CA", plan::CA_NAME),
        ] {
            let value = values
                .get(key)
                .filter(|v| !v.trim().is_empty())
                .map_or(name, String::as_str);
            let source = dir.join(value);
            if source.parent() != Some(dir) || source.file_name().is_none() {
                bail!(
                    "{key} must name a file in {}: nothing outside it is read",
                    dir.display()
                );
            }
            copy(&source, name)?;
        }
        copy(
            &dir.join(agent_core::KEY_FILE_NAME),
            agent_core::KEY_FILE_NAME,
        )?;
        let copied = guard.0.join(plan::CONF_NAME);
        create_private(&copied, plan::rewrite_tls_paths(&text).as_bytes())?;
        Ok(Self {
            dir: guard.0.clone(),
            conf: copied,
            _guard: guard,
        })
    }
}

/// Test helper: a directory link needing no privilege (junction on Windows).
#[cfg(test)]
pub(crate) fn link_dir(link: &Path, target: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap()
        .status
        .success());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instance(root: &Path, key_line: &str) -> PathBuf {
        let dir = root.join("sql-01");
        fs::create_dir_all(&dir).unwrap();
        for (name, body) in [
            ("client.crt", "crt"),
            ("client.key", "key"),
            ("ca.crt", "ca"),
        ] {
            fs::write(dir.join(name), body).unwrap();
        }
        let conf = dir.join("agent.conf");
        fs::write(
            &conf,
            format!("INSTANCE_ID=sql-01\nTLS_CERT=client.crt\n{key_line}\nTLS_CA=ca.crt\n"),
        )
        .unwrap();
        conf
    }

    #[test]
    fn snapshot_is_a_private_copy_removed_on_drop() {
        let root = tempfile::tempdir().unwrap();
        let conf = instance(root.path(), "TLS_KEY=client.key");
        let snapshot = Snapshot::take(&conf).unwrap();
        let copy = snapshot.dir.clone();
        assert_ne!(copy, conf.parent().unwrap());
        assert_eq!(snapshot.conf, copy.join("agent.conf"));
        assert_eq!(fs::read_to_string(copy.join("client.key")).unwrap(), "key");
        drop(snapshot);
        assert!(!copy.exists() && conf.is_file());
    }

    #[test]
    fn a_configured_path_outside_the_instance_folder_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let secret = root.path().join("shadow");
        fs::write(&secret, "root only").unwrap();
        for value in [
            secret.to_string_lossy().into_owned(),
            "../shadow".to_string(),
        ] {
            let conf = instance(root.path(), &format!("TLS_KEY={value}"));
            let error = Snapshot::take(&conf).map(|_| ()).unwrap_err();
            assert!(format!("{error:#}").contains("TLS_KEY"), "{error:#}");
        }
    }

    #[test]
    fn only_plain_files_are_read() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("a"), "x").unwrap();
        assert_eq!(read_plain(&root.path().join("a")).unwrap(), b"x");
        link_dir(&root.path().join("link"), root.path());
        assert!(read_plain(&root.path().join("link")).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.path().join("a"), root.path().join("sym")).unwrap();
            assert!(read_plain(&root.path().join("sym")).is_err());
            fs::hard_link(root.path().join("a"), root.path().join("hard")).unwrap();
            assert!(read_plain(&root.path().join("hard")).is_err());
        }
    }
}
