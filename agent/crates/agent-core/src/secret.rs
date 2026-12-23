//! At-rest encryption of the SQL login password (S5): AES-256-GCM with a random per-host
//! key file next to `agent.conf`. Nothing here logs or prints a password or the key.
//!
//! Stored form: `v1:<base64(nonce || ciphertext || tag)>`, with the `INSTANCE_ID` as AAD so a
//! value cannot be moved to another instance's config.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::rand::{SecureRandom, SystemRandom};
use std::fs;
use std::io::{self, Write};
use std::path::Path;

/// Name of the host key file, next to `agent.conf`.
pub const KEY_FILE_NAME: &str = "agent.key.secret";
/// Version prefix of an encrypted value.
pub const ENC_PREFIX: &str = "v1:";
const KEY_LEN: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("{what} {path}: {source}")]
    Io {
        what: &'static str,
        path: String,
        source: io::Error,
    },
    #[error("host key file {0} is missing; delete the SQL_PASSWORD_ENC line and enter the password again")]
    KeyMissing(String),
    #[error("host key file {0} is not a valid {KEY_LEN}-byte key; delete it and enter the password again")]
    KeyInvalid(String),
    #[error("encrypted value is not in the expected v1 format")]
    BadFormat,
    #[error("cannot decrypt the value: wrong host key, wrong INSTANCE_ID or corrupted data; enter the password again")]
    Decrypt,
    #[error("host key file {0} is accessible by other users or owned by another user; run: chmod 600 <file> and chown <service user> <file>")]
    KeyUnsafe(String),
    #[error("secure random generator failed")]
    Random,
    #[error("encryption failed")]
    Seal,
}

fn io_err(what: &'static str, path: &Path, source: io::Error) -> SecretError {
    SecretError::Io {
        what,
        path: path.display().to_string(),
        source,
    }
}

fn random<const N: usize>() -> Result<[u8; N], SecretError> {
    let mut buf = [0u8; N];
    SystemRandom::new()
        .fill(&mut buf)
        .map_err(|_| SecretError::Random)?;
    Ok(buf)
}

fn parse_key(bytes: Vec<u8>, path: &Path) -> Result<[u8; KEY_LEN], SecretError> {
    bytes
        .try_into()
        .map_err(|_| SecretError::KeyInvalid(path.display().to_string()))
}

/// Reads an existing host key. A missing file is [`SecretError::KeyMissing`]. On unix a key
/// with group/other permission bits, or owned by another user than the caller (root may read
/// any), is [`SecretError::KeyUnsafe`].
pub fn read_key(path: &Path) -> Result<[u8; KEY_LEN], SecretError> {
    #[cfg(unix)]
    check_unix_access(path)?;
    match fs::read(path) {
        Ok(bytes) => parse_key(bytes, path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            Err(SecretError::KeyMissing(path.display().to_string()))
        }
        Err(e) => Err(io_err("reading key file", path, e)),
    }
}

/// Returns the host key at `path`, creating it when absent. An existing key is never
/// overwritten, also under concurrent creation: the key is written to a private temp file
/// and published with an atomic hard link (fails if `path` exists), so a reader never sees a
/// partial key. Linux: mode 0600. Windows: the file inherits the restricted directory ACL
/// (SYSTEM and Administrators) set by the install.
pub fn load_or_create_key(path: &Path) -> Result<[u8; KEY_LEN], SecretError> {
    match read_key(path) {
        Err(SecretError::KeyMissing(_)) => {}
        other => return other,
    }
    create_key(path, &|from, to| fs::hard_link(from, to))
}

/// Writes a new private key file; fails when `path` exists.
fn write_new(path: &Path, key: &[u8; KEY_LEN]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(key)?;
    file.sync_all()
}

/// `link` publishes the temp file at the final path and must fail when it exists (a hard
/// link). On filesystems without hard links it falls back to creating the final path
/// exclusively: still never an overwrite, but a concurrent reader may see a partial key.
fn create_key(
    path: &Path,
    link: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> Result<[u8; KEY_LEN], SecretError> {
    let key = random::<KEY_LEN>()?;
    let tmp_name = format!(
        ".{KEY_FILE_NAME}.{}.tmp",
        random::<8>()?
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    let tmp = path.with_file_name(tmp_name);
    write_new(&tmp, &key).map_err(|e| io_err("creating key file", &tmp, e))?;
    let linked = link(&tmp, path);
    // Best effort: the published key (or the winner's) is what matters.
    let _ = fs::remove_file(&tmp);
    let published = match linked {
        Ok(()) => true,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => false,
        Err(_) => match write_new(path, &key) {
            Ok(()) => true,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => false,
            Err(e) => {
                let _ = fs::remove_file(path);
                return Err(io_err("creating key file", path, e));
            }
        },
    };
    if published {
        Ok(key)
    } else {
        read_key(path)
    }
}

#[cfg(unix)]
fn check_unix_access(path: &Path) -> Result<(), SecretError> {
    use std::os::unix::fs::MetadataExt;
    let Ok(meta) = fs::metadata(path) else {
        return Ok(()); // missing or unreadable: reported by the read itself
    };
    let uid = fs::metadata("/proc/self").map(|m| m.uid()).ok();
    let foreign = uid.is_some_and(|u| u != 0 && u != meta.uid());
    if meta.mode() & 0o077 != 0 || foreign {
        return Err(SecretError::KeyUnsafe(path.display().to_string()));
    }
    Ok(())
}

/// Encrypts `plaintext` bound to `instance_id`; returns `v1:<base64>`.
pub fn encrypt(
    key: &[u8; KEY_LEN],
    instance_id: &str,
    plaintext: &str,
) -> Result<String, SecretError> {
    let nonce_bytes = random::<NONCE_LEN>()?;
    let mut out = plaintext.as_bytes().to_vec();
    sealing_key(key)?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(instance_id.as_bytes()),
            &mut out,
        )
        .map_err(|_| SecretError::Seal)?;
    let mut blob = nonce_bytes.to_vec();
    blob.append(&mut out);
    Ok(format!("{ENC_PREFIX}{}", STANDARD.encode(blob)))
}

/// Decrypts a value produced by [`encrypt`] for the same key and `instance_id`.
pub fn decrypt(key: &[u8; KEY_LEN], instance_id: &str, value: &str) -> Result<String, SecretError> {
    let b64 = value
        .trim()
        .strip_prefix(ENC_PREFIX)
        .ok_or(SecretError::BadFormat)?;
    let blob = STANDARD.decode(b64).map_err(|_| SecretError::BadFormat)?;
    if blob.len() < NONCE_LEN + AES_256_GCM.tag_len() {
        return Err(SecretError::BadFormat);
    }
    let (nonce, sealed) = blob.split_at(NONCE_LEN);
    let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| SecretError::BadFormat)?;
    let mut buf = sealed.to_vec();
    let plain = sealing_key(key)?
        .open_in_place(nonce, Aad::from(instance_id.as_bytes()), &mut buf)
        .map_err(|_| SecretError::Decrypt)?;
    String::from_utf8(plain.to_vec()).map_err(|_| SecretError::Decrypt)
}

fn sealing_key(key: &[u8; KEY_LEN]) -> Result<LessSafeKey, SecretError> {
    UnboundKey::new(&AES_256_GCM, key)
        .map(LessSafeKey::new)
        .map_err(|_| SecretError::KeyInvalid("<key>".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_path(dir: &tempfile::TempDir) -> std::path::PathBuf {
        dir.path().join(KEY_FILE_NAME)
    }

    #[test]
    fn round_trip_and_versioned_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let key = load_or_create_key(&key_path(&dir)).unwrap();
        let enc = encrypt(&key, "prod-1", "p@ss #w0rd").unwrap();
        assert!(enc.starts_with("v1:"));
        assert!(!enc.contains("p@ss"));
        assert_eq!(decrypt(&key, "prod-1", &enc).unwrap(), "p@ss #w0rd");
        // Fresh nonce every time.
        assert_ne!(enc, encrypt(&key, "prod-1", "p@ss #w0rd").unwrap());
    }

    #[test]
    fn wrong_key_instance_or_tampering_fails_without_leaking() {
        let dir = tempfile::tempdir().unwrap();
        let key = load_or_create_key(&key_path(&dir)).unwrap();
        let other = load_or_create_key(&dir.path().join("other.secret")).unwrap();
        let enc = encrypt(&key, "prod-1", "hunter2").unwrap();

        let mut tampered = STANDARD.decode(&enc[3..]).unwrap();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        let tampered = format!("v1:{}", STANDARD.encode(tampered));

        for err in [
            decrypt(&other, "prod-1", &enc).unwrap_err(),
            decrypt(&key, "prod-2", &enc).unwrap_err(),
            decrypt(&key, "prod-1", &tampered).unwrap_err(),
        ] {
            assert!(matches!(err, SecretError::Decrypt));
            let text = err.to_string();
            assert!(text.contains("cannot decrypt"));
            assert!(!text.contains("hunter2") && !text.contains(&enc));
        }
        for bad in ["plain", "v2:AAAA", "v1:!!!", "v1:AAAA"] {
            assert!(matches!(
                decrypt(&key, "prod-1", bad),
                Err(SecretError::BadFormat)
            ));
        }
    }

    #[test]
    fn key_is_created_once_and_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = key_path(&dir);
        assert!(matches!(read_key(&path), Err(SecretError::KeyMissing(_))));
        let first = load_or_create_key(&path).unwrap();
        assert_eq!(load_or_create_key(&path).unwrap(), first);
        assert_eq!(read_key(&path).unwrap(), first);
        assert_eq!(fs::read(&path).unwrap(), first);
        // No temp file is left behind.
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn invalid_existing_key_is_rejected_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = key_path(&dir);
        fs::write(&path, b"short").unwrap();
        // Private mode, so the length check (not the permission check) is what rejects it.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert!(matches!(
            load_or_create_key(&path),
            Err(SecretError::KeyInvalid(_))
        ));
        assert_eq!(fs::read(&path).unwrap(), b"short");
    }

    #[cfg(unix)]
    #[test]
    fn key_with_group_or_other_bits_is_rejected_with_the_fix() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = key_path(&dir);
        let key = load_or_create_key(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        for result in [read_key(&path), load_or_create_key(&path)] {
            let text = result.unwrap_err().to_string();
            assert!(
                text.contains("chmod 600") && text.contains("chown"),
                "{text}"
            );
        }
        assert_eq!(fs::read(&path).unwrap(), key);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(read_key(&path).unwrap(), key);
    }

    #[test]
    fn creation_falls_back_without_hard_links_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let path = key_path(&dir);
        let unsupported = |_: &Path, _: &Path| Err(io::Error::from(io::ErrorKind::Unsupported));
        let key = create_key(&path, &unsupported).unwrap();
        assert_eq!(fs::read(&path).unwrap(), key);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        // An existing key is kept and returned, also when links are unsupported.
        assert_eq!(create_key(&path, &unsupported).unwrap(), key);
        assert_eq!(fs::read(&path).unwrap(), key);
    }

    #[test]
    fn seal_failure_has_its_own_message() {
        assert_eq!(SecretError::Seal.to_string(), "encryption failed");
    }

    #[test]
    fn concurrent_creation_yields_one_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = key_path(&dir);
        let keys: Vec<_> = (0..8)
            .map(|_| {
                let path = path.clone();
                std::thread::spawn(move || load_or_create_key(&path).unwrap())
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect();
        assert!(keys.iter().all(|k| *k == keys[0]));
        assert_eq!(fs::read(&path).unwrap(), keys[0]);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
