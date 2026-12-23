//! SQL password at rest in `agent.conf` (S5): `SQL_PASSWORD_ENC=v1:...`, AES-256-GCM with
//! the host key file next to the config (see `agent_core::load_or_create_key`).

use crate::config;
use agent_core::{decrypt_secret, encrypt_secret, load_or_create_key, read_key, KEY_FILE_NAME};
use anyhow::{Context, Result};
use std::fs;
use std::io::Write;
use std::path::Path;

/// Config key holding the encrypted password.
pub const ENC_KEY: &str = "SQL_PASSWORD_ENC";
const PLAIN_KEY: &str = "SQL_PASSWORD";
const BOM: char = '\u{feff}';

/// Key of a `KEY=VALUE` line (empty when there is no `=`), ignoring a leading UTF-8 BOM.
pub fn bare_key(raw: &str) -> &str {
    raw.strip_prefix(BOM)
        .unwrap_or(raw)
        .split_once('=')
        .map_or("", |(k, _)| k.trim())
}

/// Decrypts `value` with the host key next to the config in `conf_dir`. The error says
/// what to do and never contains the value or the key.
pub fn decrypt_password(conf_dir: &Path, instance_id: &str, value: &str) -> Result<String> {
    let key = read_key(&conf_dir.join(KEY_FILE_NAME))?;
    Ok(decrypt_secret(&key, instance_id, value)?)
}

/// Replaces a plain, non-empty `SQL_PASSWORD=` line by `SQL_PASSWORD_ENC=`, creating the host
/// key in `conf_dir` when needed. The result has exactly one `SQL_PASSWORD_ENC` line, at the
/// position of the last plain line (the one that wins when parsing): older ENC lines and
/// earlier duplicate plain lines are dropped. Every other line, comment and the order are kept
/// byte for byte. Text without a plain password is returned unchanged and creates no key.
pub fn rewrite_conf_text(text: &str, conf_dir: &Path) -> Result<String> {
    let (values, _) = config::parse_conf(text)?;
    let Some(password) = values.get(PLAIN_KEY).filter(|p| !p.is_empty()) else {
        return Ok(text.to_string());
    };
    let instance_id = config::file_instance_id(&values);
    let key = load_or_create_key(&conf_dir.join(KEY_FILE_NAME))?;
    let enc = encrypt_secret(&key, instance_id, password)?;
    let key_of = |raw: &str| bare_key(raw).to_string();
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let last_plain = lines.iter().rposition(|raw| key_of(raw) == PLAIN_KEY);
    let mut out = String::with_capacity(text.len() + enc.len());
    for (i, raw) in lines.iter().enumerate() {
        let key = key_of(raw);
        if Some(i) == last_plain {
            let body = raw.trim_end_matches(['\r', '\n']);
            if raw.starts_with(BOM) {
                out.push(BOM);
            }
            out.push_str(&format!("{ENC_KEY}={enc}"));
            out.push_str(&raw[body.len()..]);
        } else if key != PLAIN_KEY && key != ENC_KEY {
            out.push_str(raw);
        }
    }
    Ok(out)
}

/// Writes `text` to a new file that is private (0600 on unix) from the start, gives it the
/// owner and permissions `target` must keep, and has it on disk (`sync_all`) before the
/// caller renames it into place. Everything goes through the open file: a link planted
/// under either name is never followed.
fn write_private(path: &Path, text: &str, target: &Path) -> std::io::Result<()> {
    let _ = fs::remove_file(path); // a stale temp from an interrupted run
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(text.as_bytes())?;
    #[cfg(unix)]
    if let Some((uid, gid)) = owner_of(target) {
        ignore_refusal(std::os::unix::fs::fchown(&file, Some(uid), Some(gid)))?;
    }
    if let Some(m) = fs::symlink_metadata(target)
        .ok()
        .filter(fs::Metadata::is_file)
    {
        file.set_permissions(m.permissions())?;
    }
    file.sync_all()
}

/// uid/gid a rewritten file must keep: the owner of the file it replaces, else of its
/// directory (the service account owns the install dir; the writer may be root).
#[cfg_attr(not(unix), allow(dead_code))]
pub fn owner_to_apply(
    existing: Option<(u32, u32)>,
    parent: Option<(u32, u32)>,
) -> Option<(u32, u32)> {
    existing.or(parent)
}

/// The owner chosen by [`owner_to_apply`] for `target`.
#[cfg(unix)]
fn owner_of(target: &Path) -> Option<(u32, u32)> {
    use std::os::unix::fs::MetadataExt;
    let owner = |m: fs::Metadata| (m.uid(), m.gid());
    let dir = target
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let existing = fs::symlink_metadata(target).ok().map(owner);
    let parent = fs::metadata(dir).ok().map(owner);
    owner_to_apply(existing, parent)
}

/// A writer that is not root cannot give files away: that refusal is not an error.
#[cfg(unix)]
fn ignore_refusal(result: std::io::Result<()>) -> std::io::Result<()> {
    match result {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Ok(()),
        other => other,
    }
}

/// Replaces `path` by `text` (temp file + rename, same permissions and, on unix, same owner
/// as the file it replaces; a host key created beside it gets that owner too). On error the
/// file is left as it was.
pub fn write_conf_text(path: &Path, text: &str) -> Result<()> {
    let tmp = path.with_extension("conf.tmp");
    let done = write_private(&tmp, text, path)
        .with_context(|| format!("writing {}", tmp.display()))
        .and_then(|()| {
            fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
        });
    if let Err(e) = done {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    #[cfg(unix)]
    {
        let key = path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .join(KEY_FILE_NAME);
        if fs::symlink_metadata(&key).is_ok_and(|m| m.is_file()) {
            if let Some((uid, gid)) = owner_of(path) {
                // lchown: a link swapped in meanwhile is re-owned itself, not its target.
                ignore_refusal(std::os::unix::fs::lchown(&key, Some(uid), Some(gid)))
                    .with_context(|| format!("setting the owner of {}", key.display()))?;
            }
        }
    }
    Ok(())
}

/// Rewrites the config file in place (temp file + rename, same permissions); returns whether
/// it changed. The key file lives next to it. On error the file is left as it was.
#[allow(dead_code)]
pub fn rewrite_conf_file(path: &Path) -> Result<bool> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let rewritten = rewrite_conf_text(&text, dir)?;
    if rewritten == text {
        return Ok(false);
    }
    write_conf_text(path, &rewritten)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::KEY_FILE_NAME;

    const CONF: &str = "# keep me\r\nINSTANCE_ID=prod-1\r\nSQL_USER=u\r\n\r\nSQL_PASSWORD = \"p w#d\" # secret\r\nAUDIT_PATH=/a/*.sqlaudit\r\n# tail";

    #[test]
    fn rewrite_converts_plain_to_enc_preserving_every_other_line() {
        let dir = tempfile::tempdir().unwrap();
        let out = rewrite_conf_text(CONF, dir.path()).unwrap();
        assert!(!out.contains("p w#d") && !out.contains("SQL_PASSWORD="));
        let src: Vec<&str> = CONF.split("\r\n").collect();
        let dst: Vec<&str> = out.split("\r\n").collect();
        assert_eq!(src.len(), dst.len());
        for (i, (a, b)) in src.iter().zip(&dst).enumerate() {
            if i == 4 {
                assert!(b.starts_with("SQL_PASSWORD_ENC=v1:"), "{b}");
            } else {
                assert_eq!(a, b);
            }
        }
        // Round trip through the public parser + decrypt, key created next to the config.
        let (values, warnings) = crate::config::parse_conf(&out).unwrap();
        assert!(warnings.is_empty());
        assert_eq!(
            decrypt_password(dir.path(), "prod-1", &values[ENC_KEY]).unwrap(),
            "p w#d"
        );
        assert!(dir.path().join(KEY_FILE_NAME).is_file());
    }

    #[test]
    fn rewrite_leaves_text_without_a_plain_password_untouched() {
        let dir = tempfile::tempdir().unwrap();
        for text in [
            "INSTANCE_ID=a\nSQL_USER=u\n",
            "SQL_PASSWORD=\nINSTANCE_ID=a\n",
            "SQL_PASSWORD_ENC=v1:AAAA\n",
        ] {
            assert_eq!(rewrite_conf_text(text, dir.path()).unwrap(), text);
        }
        assert!(!dir.path().join(KEY_FILE_NAME).exists());
    }

    fn enc_values(text: &str) -> Vec<String> {
        text.lines()
            .filter_map(|l| l.strip_prefix("SQL_PASSWORD_ENC="))
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn plain_password_replaces_every_existing_enc_line() {
        let dir = tempfile::tempdir().unwrap();
        let out =
            rewrite_conf_text("SQL_PASSWORD=new\nSQL_PASSWORD_ENC=v1:old\n", dir.path()).unwrap();
        let encs = enc_values(&out);
        assert_eq!(encs.len(), 1, "{out}");
        assert!(!out.contains("v1:old") && !out.contains("SQL_PASSWORD=new"));
        assert_eq!(
            decrypt_password(dir.path(), "mock-instance", &encs[0]).unwrap(),
            "new"
        );
    }

    #[test]
    fn duplicate_plain_lines_collapse_into_one_enc_of_the_last() {
        let dir = tempfile::tempdir().unwrap();
        let text = "INSTANCE_ID=a\nSQL_PASSWORD=first\n# note\nSQL_PASSWORD_ENC=v1:old\nSQL_PASSWORD=last\nSQL_USER=u";
        let out = rewrite_conf_text(text, dir.path()).unwrap();
        let encs = enc_values(&out);
        assert_eq!(encs.len(), 1, "{out}");
        assert_eq!(decrypt_password(dir.path(), "a", &encs[0]).unwrap(), "last");
        assert!(out.starts_with("INSTANCE_ID=a\n# note\nSQL_PASSWORD_ENC="));
        assert!(out.ends_with("\nSQL_USER=u"));
        assert!(!out.contains("first") && !out.contains("v1:old"));
    }

    #[test]
    fn rewrite_reuses_the_existing_key() {
        let dir = tempfile::tempdir().unwrap();
        rewrite_conf_text("SQL_PASSWORD=a\n", dir.path()).unwrap();
        let key = std::fs::read(dir.path().join(KEY_FILE_NAME)).unwrap();
        rewrite_conf_text("SQL_PASSWORD=b\n", dir.path()).unwrap();
        assert_eq!(std::fs::read(dir.path().join(KEY_FILE_NAME)).unwrap(), key);
    }

    #[test]
    fn rewrite_file_is_idempotent_and_keeps_the_file_on_error() {
        let dir = tempfile::tempdir().unwrap();
        let conf = dir.path().join("agent.conf");
        std::fs::write(&conf, CONF).unwrap();
        assert!(rewrite_conf_file(&conf).unwrap());
        let after = std::fs::read_to_string(&conf).unwrap();
        assert!(after.contains("SQL_PASSWORD_ENC=v1:") && !after.contains("p w#d"));
        assert!(!rewrite_conf_file(&conf).unwrap());
        assert_eq!(std::fs::read_to_string(&conf).unwrap(), after);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);

        let bad = dir.path().join("bad.conf");
        std::fs::write(&bad, "not a config line\nSQL_PASSWORD=x\n").unwrap();
        assert!(rewrite_conf_file(&bad).is_err());
        assert_eq!(
            std::fs::read_to_string(&bad).unwrap(),
            "not a config line\nSQL_PASSWORD=x\n"
        );
    }

    #[test]
    fn decrypt_errors_name_the_fix_and_never_leak() {
        let dir = tempfile::tempdir().unwrap();
        let out = rewrite_conf_text("INSTANCE_ID=a\nSQL_PASSWORD=hunter2\n", dir.path()).unwrap();
        let enc = out
            .lines()
            .find_map(|l| l.strip_prefix("SQL_PASSWORD_ENC="))
            .unwrap();
        let wrong_instance = decrypt_password(dir.path(), "b", enc).unwrap_err();
        assert!(format!("{wrong_instance:#}").contains("cannot decrypt"));
        let empty = tempfile::tempdir().unwrap();
        let missing = decrypt_password(empty.path(), "a", enc).unwrap_err();
        assert!(format!("{missing:#}").contains("key file"));
        for e in [wrong_instance, missing] {
            let t = format!("{e:#}");
            assert!(!t.contains("hunter2") && !t.contains(enc));
        }
    }
}

#[cfg(test)]
mod bom_tests {
    use super::*;

    #[test]
    fn a_first_line_password_after_a_utf8_bom_is_encrypted() {
        let dir = tempfile::tempdir().unwrap();
        let out =
            rewrite_conf_text("\u{feff}SQL_PASSWORD=hunter2\nINSTANCE_ID=a\n", dir.path()).unwrap();
        assert!(
            !out.contains("hunter2") && !out.contains("SQL_PASSWORD="),
            "{out:?}"
        );
        assert_eq!(out.matches("SQL_PASSWORD_ENC=v1:").count(), 1, "{out:?}");
        let (values, _) = config::parse_conf(&out).unwrap();
        assert_eq!(
            decrypt_password(dir.path(), "a", &values[ENC_KEY]).unwrap(),
            "hunter2"
        );
    }
}

#[cfg(all(test, unix))]
mod owner_tests {
    use super::*;
    use std::os::unix::fs::{chown, MetadataExt};

    fn is_root() -> bool {
        let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
        crate::plan::is_root_status(&status)
    }

    #[test]
    fn writing_keeps_the_owner_of_the_conf_and_gives_a_new_key_the_same_owner() {
        if !is_root() {
            assert!(
                std::env::var_os("SQLAUDIT_REQUIRE_ROOT_TESTS").is_none(),
                "SQLAUDIT_REQUIRE_ROOT_TESTS is set but the test is not running as root"
            );
            eprintln!("skipped: needs root to chown");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let conf = dir.path().join("agent.conf");
        fs::write(&conf, "INSTANCE_ID=a\n").unwrap();
        chown(&conf, Some(12345), Some(23456)).unwrap();
        let text = rewrite_conf_text("INSTANCE_ID=a\nSQL_PASSWORD=x\n", dir.path()).unwrap();
        write_conf_text(&conf, &text).unwrap();
        let meta = fs::metadata(&conf).unwrap();
        assert_eq!((meta.uid(), meta.gid()), (12345, 23456));
        let key = fs::metadata(dir.path().join(KEY_FILE_NAME)).unwrap();
        assert_eq!((key.uid(), key.gid()), (12345, 23456));
    }
}

#[cfg(test)]
mod owner_decision_tests {
    use super::owner_to_apply;

    #[test]
    fn owner_comes_from_the_replaced_file_else_the_parent_dir() {
        assert_eq!(owner_to_apply(Some((1, 2)), Some((3, 4))), Some((1, 2)));
        assert_eq!(owner_to_apply(None, Some((3, 4))), Some((3, 4)));
        assert_eq!(owner_to_apply(None, None), None);
    }
}
