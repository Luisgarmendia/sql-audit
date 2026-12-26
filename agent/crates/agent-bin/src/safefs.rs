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
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        m.file_type().is_file() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
    }
    #[cfg(not(any(unix, windows)))]
    {
        m.file_type().is_file()
    }
}

#[cfg(unix)]
fn same_file(a: &Metadata, b: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

#[cfg(windows)]
fn same_file(a: &Metadata, b: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    a.file_attributes() == b.file_attributes()
        && a.creation_time() == b.creation_time()
        && a.last_write_time() == b.last_write_time()
        && a.file_size() == b.file_size()
}

#[cfg(not(any(unix, windows)))]
fn same_file(_a: &Metadata, _b: &Metadata) -> bool {
    false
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
    #[cfg(windows)]
    {
        // Do not traverse a reparse point swapped in at the final component.
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        std::os::windows::fs::OpenOptionsExt::custom_flags(
            &mut options,
            FILE_FLAG_OPEN_REPARSE_POINT,
        );
    }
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

/// Lexically rejects absolute paths and path components that can leave the folder
/// under either separator, including Windows drive and root forms.
pub(crate) fn stays_in_dir(value: &str) -> bool {
    let v = value.trim();
    if v.is_empty() || v.starts_with('/') || v.starts_with('\\') {
        return false;
    }
    let bytes = v.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return false;
    }
    !v.split(['/', '\\']).any(|part| part == "..")
}

/// Marker for a TLS path that names no file; `Snapshot::take` treats it as absent.
#[derive(Debug)]
struct MissingSource;

impl std::fmt::Display for MissingSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("missing file")
    }
}

impl std::error::Error for MissingSource {}

/// Resolves a TLS path from the config against `dir`, rejecting absolute paths, parent
/// traversal and links that lead out of it. Returns the canonical path to read.
fn contained_source(dir: &Path, real_dir: &Path, value: &str, key: &str) -> Result<PathBuf> {
    let refuse = || {
        format!(
            "{key} must name a file in {}: nothing outside it is read",
            dir.display()
        )
    };
    if !stays_in_dir(value) {
        bail!("{}", refuse());
    }
    let source = dir.join(value);
    if source.file_name().is_none() {
        bail!("{}", refuse());
    }
    match fs::canonicalize(&source) {
        Ok(real) if real.starts_with(real_dir) => Ok(real),
        Ok(_) => bail!("{}", refuse()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(MissingSource.into()),
        Err(_) => bail!("{}", refuse()),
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
        let real_dir =
            fs::canonicalize(dir).with_context(|| format!("reading {}", dir.display()))?;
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
            match contained_source(dir, &real_dir, value, key) {
                Ok(source) => copy(&source, name)?,
                Err(error) if error.downcast_ref::<MissingSource>().is_some() => {}
                Err(error) => return Err(error),
            }
        }
        match contained_source(dir, &real_dir, agent_core::KEY_FILE_NAME, "host key") {
            Ok(source) => copy(&source, agent_core::KEY_FILE_NAME)?,
            Err(error) if error.downcast_ref::<MissingSource>().is_some() => {}
            Err(error) => return Err(error),
        }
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
    fn relative_tls_paths_inside_the_folder_are_snapshotted() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("sql-01");
        fs::create_dir_all(dir.join("certs")).unwrap();
        fs::write(dir.join("certs").join("client.crt"), "crt").unwrap();
        fs::write(dir.join("client.key"), "key").unwrap();
        fs::write(dir.join("ca.crt"), "ca").unwrap();
        let conf = dir.join("agent.conf");
        fs::write(
            &conf,
            "INSTANCE_ID=sql-01\nTLS_CERT=certs/client.crt\nTLS_KEY=client.key\nTLS_CA=ca.crt\n",
        )
        .unwrap();
        let snapshot = Snapshot::take(&conf).unwrap();
        assert_eq!(
            fs::read_to_string(snapshot.dir.join(plan::CERT_NAME)).unwrap(),
            "crt"
        );
        assert_eq!(
            fs::read_to_string(snapshot.dir.join(plan::KEY_NAME)).unwrap(),
            "key"
        );
        assert_eq!(
            fs::read_to_string(snapshot.dir.join(plan::CA_NAME)).unwrap(),
            "ca"
        );
    }

    #[test]
    fn only_paths_that_stay_inside_the_folder_are_accepted() {
        for allowed in [
            "client.crt",
            "./client.crt",
            "certs/client.crt",
            "a/b/c.pem",
        ] {
            assert!(stays_in_dir(allowed), "{allowed}");
        }
        let mut rejected = vec![
            "../shadow",
            "certs/../../shadow",
            "/etc/passwd",
            "",
            "  ",
            r"\rooted\file",
            r"C:\Windows\system32",
            r"C:drive-relative",
            r"\\server\share\file",
        ];
        #[cfg(windows)]
        rejected.push(r"D:\secret\client.key");
        for value in rejected {
            assert!(!stays_in_dir(value), "{value}");
        }
    }

    #[test]
    fn contained_source_returns_the_canonical_path() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("sql-01");
        fs::create_dir_all(dir.join("certs")).unwrap();
        fs::write(dir.join("certs").join("a.txt"), "x").unwrap();
        let real_dir = fs::canonicalize(&dir).unwrap();
        let source = contained_source(&dir, &real_dir, "certs/a.txt", "TLS_CA").unwrap();
        assert_eq!(
            source,
            fs::canonicalize(dir.join("certs").join("a.txt")).unwrap()
        );
    }

    #[test]
    fn same_file_compares_file_identity() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("a");
        let b = root.path().join("b");
        fs::write(&a, "a").unwrap();
        fs::write(&b, "longer").unwrap();
        let ma = fs::metadata(&a).unwrap();
        let mb = fs::metadata(&b).unwrap();
        assert!(!same_file(&ma, &mb));
        assert!(same_file(&ma, &fs::metadata(&a).unwrap()));
    }

    #[test]
    fn a_link_escaping_the_folder_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let (dir, secret) = (root.path().join("sql-01"), root.path().join("secret"));
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&secret).unwrap();
        fs::write(secret.join("ca.crt"), "outside").unwrap();
        link_dir(&dir.join("escape"), &secret);
        let conf = dir.join("agent.conf");
        fs::write(
            &conf,
            "INSTANCE_ID=sql-01\nTLS_CERT=client.crt\nTLS_KEY=client.key\nTLS_CA=escape/ca.crt\n",
        )
        .unwrap();
        let error = Snapshot::take(&conf).map(|_| ()).unwrap_err();
        assert!(format!("{error:#}").contains("TLS_CA"), "{error:#}");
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
