//! All-or-nothing replacement of the installed payload files during an upgrade.
//!
//! Process waiting, copying, renaming, sleeping and service start go through [`Ops`] so the
//! sequence is testable in a temp dir without real processes or services.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sql_audit_desktop::i18n;

use crate::sys;

/// Upper bound for waiting on a terminated process and for retrying a sharing violation.
pub const WAIT_LIMIT: Duration = Duration::from_secs(30);
const FIRST_DELAY: Duration = Duration::from_millis(100);
const MAX_DELAY: Duration = Duration::from_secs(2);
/// Windows ERROR_SHARING_VIOLATION.
const SHARING_VIOLATION: i32 = 32;
/// Windows ERROR_ACCESS_DENIED: what replacing an executable that is still exiting returns.
const ACCESS_DENIED: i32 = 5;

pub trait Ops {
    fn copy(&mut self, from: &Path, to: &Path) -> io::Result<u64>;
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()>;
    fn sleep(&mut self, d: Duration);
    fn desktop_running(&mut self) -> Result<bool, String>;
    fn start_service(&mut self) -> Result<(), String>;
}

pub struct RealOps;

impl Ops for RealOps {
    fn copy(&mut self, from: &Path, to: &Path) -> io::Result<u64> {
        std::fs::copy(from, to)
    }
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)
    }
    fn sleep(&mut self, d: Duration) {
        std::thread::sleep(d);
    }
    fn desktop_running(&mut self) -> Result<bool, String> {
        sys::desktop_running()
    }
    fn start_service(&mut self) -> Result<(), String> {
        sys::start_service()
    }
}

#[derive(Debug, Clone)]
pub struct Item {
    pub src: PathBuf,
    pub dst: PathBuf,
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

fn name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn is_locked(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(SHARING_VIOLATION | ACCESS_DENIED))
}

/// Waits until the terminated desktop process has exited (at most [`WAIT_LIMIT`]).
/// A process that is still there afterwards only warns: locked files fall back to rename-aside.
pub fn wait_for_desktop_exit(
    ops: &mut dyn Ops,
    on_line: &mut dyn FnMut(String),
) -> Result<(), String> {
    let mut waited = Duration::ZERO;
    let mut delay = FIRST_DELAY;
    while ops.desktop_running()? {
        if waited >= WAIT_LIMIT {
            on_line(i18n::t_fmt(
                "platform_setup.upgrade.desktop_still_running",
                &[("seconds", &WAIT_LIMIT.as_secs().to_string())],
            ));
            return Ok(());
        }
        let d = step(waited, delay);
        ops.sleep(d);
        waited += d;
        delay = (delay * 2).min(MAX_DELAY);
    }
    on_line(i18n::t("platform_setup.upgrade.desktop_exited").to_string());
    Ok(())
}

/// Next backoff step, clipped so the total sleep never exceeds [`WAIT_LIMIT`].
fn step(waited: Duration, delay: Duration) -> Duration {
    delay.min(WAIT_LIMIT.saturating_sub(waited))
}

/// Runs `f`, retrying a sharing violation or access denied with backoff for at most [`WAIT_LIMIT`].
fn retry<T>(ops: &mut dyn Ops, mut f: impl FnMut(&mut dyn Ops) -> io::Result<T>) -> io::Result<T> {
    let mut waited = Duration::ZERO;
    let mut delay = FIRST_DELAY;
    loop {
        match f(ops) {
            Err(e) if is_locked(&e) && waited < WAIT_LIMIT => {
                let d = step(waited, delay);
                ops.sleep(d);
                waited += d;
                delay = (delay * 2).min(MAX_DELAY);
            }
            other => return other,
        }
    }
}

/// Moves `from` onto `dst`. A destination that stays locked is renamed aside to
/// `<name>.old` first; `held` says what the destination holds before this call (`"original"`
/// when installing, `"new version"` when rolling back) so messages never mislabel it.
fn place(
    ops: &mut dyn Ops,
    from: &Path,
    dst: &Path,
    held: &str,
    on_line: &mut dyn FnMut(String),
) -> io::Result<()> {
    match retry(ops, |o| o.rename(from, dst)) {
        Err(e) if is_locked(&e) => {
            let aside = with_suffix(dst, ".old");
            let _ = std::fs::remove_file(&aside);
            retry(ops, |o| o.rename(dst, &aside))?;
            on_line(i18n::t_fmt(
                "platform_setup.upgrade.renamed_aside",
                &[
                    ("path", &dst.display().to_string()),
                    ("aside", &aside.display().to_string()),
                ],
            ));
            if let Err(e) = retry(ops, |o| o.rename(from, dst)) {
                // Never leave the destination name empty: put the previous content back.
                return Err(match retry(ops, |o| o.rename(&aside, dst)) {
                    Ok(()) => e,
                    Err(r) => io::Error::other(i18n::t_fmt(
                        "platform_setup.upgrade.left_at",
                        &[
                            ("error", &e.to_string()),
                            ("held", held),
                            ("aside", &aside.display().to_string()),
                            ("rollback", &r.to_string()),
                        ],
                    )),
                });
            }
            Ok(())
        }
        other => other,
    }
}

fn remove_quiet(path: &Path) {
    let _ = std::fs::remove_file(path);
}

fn stage(
    ops: &mut dyn Ops,
    item: &Item,
    tmp: &Path,
    on_line: &mut dyn FnMut(String),
) -> Result<(), String> {
    let expected = sha256_file(&item.src).map_err(|e| {
        i18n::t_fmt(
            "platform_setup.upgrade.cannot_read",
            &[
                ("path", &item.src.display().to_string()),
                ("error", &e.to_string()),
            ],
        )
    })?;
    retry(ops, |o| o.copy(&item.src, tmp)).map_err(|e| {
        i18n::t_fmt(
            "platform_setup.upgrade.cannot_copy",
            &[("name", &name(&item.dst)), ("error", &e.to_string())],
        )
    })?;
    let actual = sha256_file(tmp).map_err(|e| {
        i18n::t_fmt(
            "platform_setup.upgrade.cannot_verify",
            &[("name", &name(&item.dst)), ("error", &e.to_string())],
        )
    })?;
    if actual != expected {
        return Err(i18n::t_fmt(
            "platform_setup.upgrade.sha_mismatch",
            &[
                ("name", &name(&item.dst)),
                ("expected", &expected),
                ("actual", &actual),
            ],
        ));
    }
    on_line(i18n::t_fmt(
        "platform_setup.upgrade.staged",
        &[
            ("path", &tmp.display().to_string()),
            ("expected", &expected),
        ],
    ));
    Ok(())
}

struct Replaced {
    dst: PathBuf,
    backup: Option<PathBuf>,
}

/// Replaces every destination or none: all files are copied to `<dst>.new` and verified
/// against the payload first; if a replacement then fails the already replaced files are
/// restored and, when `restart_service` is set, the previous service is started again.
/// The error names the failing file and the reason.
pub fn replace_all(
    ops: &mut dyn Ops,
    items: &[Item],
    restart_service: bool,
    on_line: &mut dyn FnMut(String),
) -> Result<(), String> {
    let result = replace_inner(ops, items, on_line);
    if result.is_err() && restart_service {
        match ops.start_service() {
            Ok(()) => {
                on_line(i18n::t("platform_setup.upgrade.previous_service_started").to_string())
            }
            Err(e) => on_line(i18n::t_fmt(
                "platform_setup.upgrade.cannot_start_previous_service",
                &[("error", &e)],
            )),
        }
    }
    result
}

fn replace_inner(
    ops: &mut dyn Ops,
    items: &[Item],
    on_line: &mut dyn FnMut(String),
) -> Result<(), String> {
    for item in items {
        remove_quiet(&with_suffix(&item.dst, ".old"));
        remove_quiet(&with_suffix(&item.dst, ".new"));
        remove_quiet(&with_suffix(&item.dst, ".bak"));
    }
    for item in items {
        let tmp = with_suffix(&item.dst, ".new");
        if let Err(e) = stage(ops, item, &tmp, on_line) {
            for it in items {
                remove_quiet(&with_suffix(&it.dst, ".new"));
            }
            return Err(e);
        }
    }
    let mut done: Vec<Replaced> = Vec::new();
    for item in items {
        let tmp = with_suffix(&item.dst, ".new");
        match replace_one(ops, &tmp, &item.dst, on_line) {
            Ok(backup) => {
                on_line(i18n::t_fmt(
                    "platform_setup.upgrade.replaced",
                    &[("path", &item.dst.display().to_string())],
                ));
                done.push(Replaced {
                    dst: item.dst.clone(),
                    backup,
                });
            }
            Err(e) => {
                let msg = i18n::t_fmt(
                    "platform_setup.upgrade.cannot_replace",
                    &[
                        ("path", &item.dst.display().to_string()),
                        ("error", &e.to_string()),
                    ],
                );
                on_line(i18n::t_fmt(
                    "platform_setup.core.fail_line",
                    &[("message", &msg)],
                ));
                for it in items {
                    remove_quiet(&with_suffix(&it.dst, ".new"));
                }
                let failures = rollback(ops, done, on_line);
                return Err(std::iter::once(msg)
                    .chain(failures)
                    .collect::<Vec<_>>()
                    .join("; "));
            }
        }
    }
    for r in &done {
        if let Some(b) = &r.backup {
            remove_quiet(b);
        }
    }
    Ok(())
}

fn replace_one(
    ops: &mut dyn Ops,
    tmp: &Path,
    dst: &Path,
    on_line: &mut dyn FnMut(String),
) -> io::Result<Option<PathBuf>> {
    let backup = if dst.exists() {
        let b = with_suffix(dst, ".bak");
        retry(ops, |o| o.copy(dst, &b))?;
        Some(b)
    } else {
        None
    };
    if let Err(e) = place(ops, tmp, dst, "original", on_line) {
        if let Some(b) = &backup {
            remove_quiet(b);
        }
        return Err(e);
    }
    Ok(backup)
}

/// Restores every replaced file from its backup (rename back, then copy). Returns one
/// message per file that could not be restored; its `.bak` is kept in that case.
fn rollback(
    ops: &mut dyn Ops,
    done: Vec<Replaced>,
    on_line: &mut dyn FnMut(String),
) -> Vec<String> {
    let mut failures = Vec::new();
    for r in done.into_iter().rev() {
        let aside = with_suffix(&r.dst, ".old");
        let restored = match &r.backup {
            Some(b) => place(ops, b, &r.dst, "new version", on_line).or_else(|first| {
                retry(ops, |o| o.copy(b, &r.dst))
                    .map(|_| remove_quiet(b))
                    .map_err(|e| {
                        i18n::t_fmt(
                            "platform_setup.upgrade.copy_suffix",
                            &[("first", &first.to_string()), ("error", &e.to_string())],
                        )
                    })
                    .map_err(io::Error::other)
            }),
            None => std::fs::remove_file(&r.dst),
        };
        match restored {
            Ok(()) => {
                remove_quiet(&aside);
                on_line(i18n::t_fmt(
                    "platform_setup.upgrade.restored",
                    &[("path", &r.dst.display().to_string())],
                ));
            }
            Err(e) => {
                // The destination must never stay missing: as a last resort the new
                // payload (moved aside, or still in place) is put back so a runnable binary exists.
                if !r.dst.exists() && aside.exists() {
                    let back = retry(ops, |o| o.rename(&aside, &r.dst))
                        .or_else(|_| retry(ops, |o| o.copy(&aside, &r.dst)).map(|_| ()));
                    if back.is_ok() {
                        remove_quiet(&aside);
                    }
                }
                let state = match (r.dst.exists(), aside.exists()) {
                    (true, _) => i18n::t_fmt(
                        "platform_setup.upgrade.state_new_in_place",
                        &[("path", &r.dst.display().to_string())],
                    ),
                    (false, true) => i18n::t_fmt(
                        "platform_setup.upgrade.state_missing_new_at",
                        &[
                            ("path", &r.dst.display().to_string()),
                            ("aside", &aside.display().to_string()),
                        ],
                    ),
                    (false, false) => i18n::t_fmt(
                        "platform_setup.upgrade.state_missing",
                        &[("path", &r.dst.display().to_string())],
                    ),
                };
                let kept = match &r.backup {
                    Some(b) => i18n::t_fmt(
                        "platform_setup.upgrade.kept_original",
                        &[("state", &state), ("backup", &b.display().to_string())],
                    ),
                    None => i18n::t_fmt("platform_setup.upgrade.kept_none", &[("state", &state)]),
                };
                let msg = i18n::t_fmt(
                    "platform_setup.upgrade.could_not_restore",
                    &[
                        ("path", &r.dst.display().to_string()),
                        ("error", &e.to_string()),
                        ("kept", &kept),
                    ],
                );
                on_line(i18n::t_fmt(
                    "platform_setup.core.fail_line",
                    &[("message", &msg)],
                ));
                failures.push(msg);
            }
        }
    }
    failures
}

fn sha256_file(path: &Path) -> io::Result<String> {
    use io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        ctx.update(&buf[..n]);
    }
    Ok(ctx
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "sqlaudit-upgrade-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[derive(Default)]
    struct Fake {
        calls: Vec<String>,
        slept: Duration,
        running_polls: usize,
        /// file name -> remaining sharing violations on rename onto it.
        locked_renames: Vec<(String, usize)>,
        /// file names that cannot be renamed onto while they exist (a locked exe).
        locked_while_exists: Vec<String>,
        /// file names whose rename onto them always fails with this OS error.
        fail_rename: Vec<(String, i32)>,
        corrupt_staged: bool,
        started: usize,
        /// OS error of the lock simulation (0 = sharing violation).
        lock_code: i32,
        /// final placement (<name>.new -> <name>) fails while the destination is missing.
        fail_place_when_missing: Vec<String>,
        /// restoring a backup (rename or copy from *.bak) fails.
        fail_restore_rename: bool,
        fail_restore_copy: bool,
        /// remaining renames from *.old that fail with a non-transient error.
        fail_old_renames: usize,
        /// the locked_while_exists simulation only applies to renames from *.bak.
        lock_only_for_bak: bool,
    }

    impl Fake {
        fn lock_err(&self) -> io::Error {
            io::Error::from_raw_os_error(if self.lock_code == 0 {
                SHARING_VIOLATION
            } else {
                self.lock_code
            })
        }
    }

    impl Ops for Fake {
        fn copy(&mut self, from: &Path, to: &Path) -> io::Result<u64> {
            self.calls.push(format!("copy {}", name(to)));
            if self.fail_restore_copy && name(from).ends_with(".bak") {
                return Err(io::Error::from_raw_os_error(21));
            }
            let n = std::fs::copy(from, to)?;
            if self.corrupt_staged && name(to).ends_with(".new") {
                std::fs::write(to, b"corrupt")?;
            }
            Ok(n)
        }
        fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
            self.calls
                .push(format!("rename {} {}", name(from), name(to)));
            let n = name(to);
            for (f, left) in &mut self.locked_renames {
                if *f == n && *left > 0 {
                    *left -= 1;
                    return Err(self.lock_err());
                }
            }
            if to.exists()
                && self.locked_while_exists.contains(&n)
                && (!self.lock_only_for_bak || name(from).ends_with(".bak"))
            {
                return Err(self.lock_err());
            }
            if self.fail_old_renames > 0 && name(from).ends_with(".old") {
                self.fail_old_renames -= 1;
                return Err(io::Error::from_raw_os_error(21));
            }
            if self.fail_restore_rename && name(from).ends_with(".bak") {
                return Err(io::Error::from_raw_os_error(21));
            }
            if !to.exists()
                && name(from).ends_with(".new")
                && self.fail_place_when_missing.contains(&n)
            {
                return Err(io::Error::from_raw_os_error(21));
            }
            for (f, code) in &self.fail_rename {
                if *f == n {
                    return Err(io::Error::from_raw_os_error(*code));
                }
            }
            std::fs::rename(from, to)
        }
        fn sleep(&mut self, d: Duration) {
            self.calls.push("sleep".into());
            self.slept += d;
        }
        fn desktop_running(&mut self) -> Result<bool, String> {
            self.calls.push("poll".into());
            if self.running_polls > 0 {
                self.running_polls -= 1;
                return Ok(true);
            }
            Ok(false)
        }
        fn start_service(&mut self) -> Result<(), String> {
            self.started += 1;
            Ok(())
        }
    }

    fn setup(tag: &str, files: &[(&str, &str, Option<&str>)]) -> (PathBuf, Vec<Item>) {
        let root = temp_root(tag);
        let (src, dst) = (root.join("src"), root.join("dst"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let mut items = Vec::new();
        for (n, new, old) in files {
            std::fs::write(src.join(n), new).unwrap();
            if let Some(old) = old {
                std::fs::write(dst.join(n), old).unwrap();
            }
            items.push(Item {
                src: src.join(n),
                dst: dst.join(n),
            });
        }
        (root, items)
    }

    fn read(p: &Path) -> Option<String> {
        std::fs::read_to_string(p).ok()
    }

    #[test]
    fn waits_for_the_terminated_process_before_replacing() {
        let mut ops = Fake {
            running_polls: 3,
            ..Default::default()
        };
        let mut lines = Vec::new();
        wait_for_desktop_exit(&mut ops, &mut |l| lines.push(l)).unwrap();
        assert_eq!(
            ops.calls,
            ["poll", "sleep", "poll", "sleep", "poll", "sleep", "poll"]
        );
        assert!(lines.iter().any(|l| l.starts_with("[OK]")), "{lines:?}");
    }

    #[test]
    fn wait_gives_up_after_the_limit_with_a_warning() {
        let mut ops = Fake {
            running_polls: usize::MAX,
            ..Default::default()
        };
        let mut lines = Vec::new();
        wait_for_desktop_exit(&mut ops, &mut |l| lines.push(l)).unwrap();
        assert_eq!(ops.slept, WAIT_LIMIT);
        assert!(lines.iter().any(|l| l.starts_with("[WARN]")), "{lines:?}");
    }

    #[test]
    fn sharing_violation_is_retried_then_succeeds() {
        let (root, items) = setup("retry", &[("a.exe", "new", Some("old"))]);
        let mut ops = Fake {
            locked_renames: vec![("a.exe".into(), 3)],
            ..Default::default()
        };
        replace_all(&mut ops, &items, true, &mut |_| {}).unwrap();
        let got = read(&items[0].dst);
        let leftovers = (
            items[0].dst.with_extension("exe.old").exists(),
            items[0].dst.with_extension("exe.bak").exists(),
            items[0].dst.with_extension("exe.new").exists(),
        );
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(got.as_deref(), Some("new"));
        assert_eq!(leftovers, (false, false, false));
        assert_eq!(ops.calls.iter().filter(|c| *c == "sleep").count(), 3);
        assert_eq!(ops.started, 0);
    }

    #[test]
    fn still_locked_is_renamed_aside_and_old_removed_next_install() {
        let (root, items) = setup("aside", &[("a.exe", "new", Some("old"))]);
        let mut ops = Fake {
            locked_while_exists: vec!["a.exe".into()],
            ..Default::default()
        };
        let mut lines = Vec::new();
        let r = replace_all(&mut ops, &items, false, &mut |l| lines.push(l));
        let old = items[0].dst.with_extension("exe.old");
        let (got, old_content) = (read(&items[0].dst), read(&old));
        r.unwrap();
        assert_eq!(got.as_deref(), Some("new"));
        assert_eq!(old_content.as_deref(), Some("old"));
        assert!(ops.slept >= WAIT_LIMIT, "retried for the full budget");
        assert!(
            lines.iter().any(|l| l.contains("renamed aside")),
            "{lines:?}"
        );

        // next install removes the leftover .old
        std::fs::write(items[0].src.clone(), "newer").unwrap();
        let mut ops = Fake::default();
        replace_all(&mut ops, &items, false, &mut |_| {}).unwrap();
        let after = (old.exists(), read(&items[0].dst));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(after, (false, Some("newer".to_string())));
    }

    #[test]
    fn later_failure_restores_replaced_files_restarts_service_and_names_the_file() {
        let (root, items) = setup(
            "rollback",
            &[
                ("a.exe", "new-a", Some("old-a")),
                ("b.exe", "new-b", Some("old-b")),
                ("c.exe", "new-c", None),
            ],
        );
        let mut ops = Fake {
            fail_rename: vec![("c.exe".into(), 21)],
            ..Default::default()
        };
        let mut lines = Vec::new();
        let err = replace_all(&mut ops, &items, true, &mut |l| lines.push(l)).unwrap_err();
        let state: Vec<_> = items.iter().map(|i| read(&i.dst)).collect();
        let stray = std::fs::read_dir(root.join("dst")).unwrap().count();
        let _ = std::fs::remove_dir_all(&root);
        assert!(
            err.contains("c.exe") && err.contains("os error 21"),
            "{err}"
        );
        assert_eq!(
            ops.slept,
            Duration::ZERO,
            "a non-transient error is not retried"
        );
        assert_eq!(
            state,
            [Some("old-a".to_string()), Some("old-b".to_string()), None]
        );
        assert_eq!(stray, 2, "no .new/.bak/.old left behind");
        assert_eq!(ops.started, 1);
        assert!(
            lines.iter().any(|l| l.contains("started again")),
            "{lines:?}"
        );
    }

    #[test]
    fn access_denied_is_retried_like_a_sharing_violation() {
        let (root, items) = setup("denied", &[("a.exe", "new", Some("old"))]);
        let mut ops = Fake {
            lock_code: 5,
            locked_renames: vec![("a.exe".into(), 2)],
            ..Default::default()
        };
        let r = replace_all(&mut ops, &items, false, &mut |_| {});
        let got = read(&items[0].dst);
        let _ = std::fs::remove_dir_all(&root);
        r.unwrap();
        assert_eq!(got.as_deref(), Some("new"));
        assert_eq!(ops.calls.iter().filter(|c| *c == "sleep").count(), 2);
    }

    #[test]
    fn access_denied_destination_is_renamed_aside() {
        let (root, items) = setup("denied-aside", &[("a.exe", "new", Some("old"))]);
        let mut ops = Fake {
            lock_code: 5,
            locked_while_exists: vec!["a.exe".into()],
            ..Default::default()
        };
        let r = replace_all(&mut ops, &items, false, &mut |_| {});
        let (got, old) = (
            read(&items[0].dst),
            read(&items[0].dst.with_extension("exe.old")),
        );
        let _ = std::fs::remove_dir_all(&root);
        r.unwrap();
        assert_eq!(got.as_deref(), Some("new"));
        assert_eq!(old.as_deref(), Some("old"));
    }

    #[test]
    fn failed_placement_after_aside_puts_the_original_back() {
        let (root, items) = setup("strand", &[("a.exe", "new", Some("old"))]);
        let mut ops = Fake {
            locked_while_exists: vec!["a.exe".into()],
            fail_place_when_missing: vec!["a.exe".into()],
            ..Default::default()
        };
        let err = replace_all(&mut ops, &items, false, &mut |_| {}).unwrap_err();
        let names = dir_names(&root);
        let got = read(&items[0].dst);
        let _ = std::fs::remove_dir_all(&root);
        assert!(err.contains("a.exe"), "{err}");
        assert_eq!(got.as_deref(), Some("old"));
        assert_eq!(names, ["a.exe"]);
    }

    fn dir_names(root: &Path) -> Vec<String> {
        let mut v: Vec<_> = std::fs::read_dir(root.join("dst"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn rollback_leaves_no_old_new_or_bak_after_a_rename_aside() {
        let (root, items) = setup(
            "rollback-aside",
            &[
                ("a.exe", "new-a", Some("old-a")),
                ("b.exe", "new-b", Some("old-b")),
            ],
        );
        let mut ops = Fake {
            locked_while_exists: vec!["a.exe".into()],
            fail_rename: vec![("b.exe".into(), 21)],
            ..Default::default()
        };
        let err = replace_all(&mut ops, &items, false, &mut |_| {}).unwrap_err();
        let names = dir_names(&root);
        let state: Vec<_> = items.iter().map(|i| read(&i.dst)).collect();
        let _ = std::fs::remove_dir_all(&root);
        assert!(err.contains("b.exe"), "{err}");
        assert_eq!(names, ["a.exe", "b.exe"]);
        assert_eq!(
            state,
            [Some("old-a".to_string()), Some("old-b".to_string())]
        );
    }

    fn two_files_second_fails(tag: &str, mut ops: Fake) -> (PathBuf, Vec<Item>, String) {
        let (root, items) = setup(
            tag,
            &[
                ("a.exe", "new-a", Some("old-a")),
                ("b.exe", "new-b", Some("old-b")),
            ],
        );
        ops.fail_rename.push(("b.exe".into(), 21));
        let err = replace_all(&mut ops, &items, false, &mut |_| {}).unwrap_err();
        (root, items, err)
    }

    #[test]
    fn restore_falls_back_to_copying_the_backup() {
        let (root, items, err) = two_files_second_fails(
            "restore-copy",
            Fake {
                fail_restore_rename: true,
                ..Default::default()
            },
        );
        let names = dir_names(&root);
        let got = read(&items[0].dst);
        let _ = std::fs::remove_dir_all(&root);
        assert!(err.contains("b.exe"), "{err}");
        assert_eq!(got.as_deref(), Some("old-a"));
        assert_eq!(names, ["a.exe", "b.exe"]);
    }

    #[test]
    fn failed_restore_is_reported_and_keeps_the_only_copy() {
        let (root, items, err) = two_files_second_fails(
            "restore-fail",
            Fake {
                fail_restore_rename: true,
                fail_restore_copy: true,
                ..Default::default()
            },
        );
        let names = dir_names(&root);
        let bak = read(&items[0].dst.with_extension("exe.bak"));
        let _ = std::fs::remove_dir_all(&root);
        assert!(err.contains("b.exe"), "{err}");
        assert!(
            err.contains("could not restore") && err.contains("a.exe"),
            "{err}"
        );
        assert!(err.contains("only remaining copy"), "{err}");
        assert_eq!(bak.as_deref(), Some("old-a"));
        assert!(names.contains(&"a.exe.bak".to_string()), "{names:?}");
    }

    #[test]
    fn retry_sleeps_at_most_the_limit_in_total() {
        let mut ops = Fake {
            locked_renames: vec![("x".into(), usize::MAX)],
            ..Default::default()
        };
        let r = retry(&mut ops, |o| o.rename(Path::new("y"), Path::new("x")));
        assert!(r.is_err());
        assert_eq!(ops.slept, WAIT_LIMIT);
    }

    #[test]
    fn double_fault_never_leaves_the_destination_missing_or_mislabels_content() {
        let (root, items) = setup(
            "double-fault",
            &[
                ("a.exe", "new-a", Some("old-a")),
                ("b.exe", "new-b", Some("old-b")),
            ],
        );
        // Forward: a replaces normally. b fails. Rollback of a: its destination is locked, the
        // moved-aside new payload cannot be renamed back once, and the backup restore and
        // copy both fail.
        let mut ops = Fake {
            fail_rename: vec![("b.exe".into(), 21)],
            fail_restore_rename: true,
            fail_restore_copy: true,
            fail_old_renames: 1,
            ..Default::default()
        };
        ops.locked_while_exists = vec!["a.exe".into()];
        // Let the forward replacement of a.exe succeed: only lock once the backup restore runs.
        ops.lock_only_for_bak = true;
        let mut lines = Vec::new();
        let err = replace_all(&mut ops, &items, false, &mut |l| lines.push(l)).unwrap_err();
        let (dst, bak, old) = (
            read(&items[0].dst),
            read(&items[0].dst.with_extension("exe.bak")),
            items[0].dst.with_extension("exe.old").exists(),
        );
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(dst.as_deref(), Some("new-a"), "{err}");
        assert_eq!(bak.as_deref(), Some("old-a"));
        assert!(!old);
        assert!(
            err.contains("could not restore") && err.contains("a.exe"),
            "{err}"
        );
        assert!(err.contains("new version"), "{err}");
        assert!(err.contains("only remaining copy"), "{err}");
        assert!(!err.contains("original is also at"), "{err}");
        assert!(!err.contains("original is left at"), "{err}");
    }

    #[test]
    fn sha256_mismatch_replaces_nothing() {
        let (root, items) = setup(
            "sha",
            &[
                ("a.exe", "new-a", Some("old-a")),
                ("b.exe", "new-b", Some("old-b")),
            ],
        );
        let mut ops = Fake {
            corrupt_staged: true,
            ..Default::default()
        };
        let err = replace_all(&mut ops, &items, true, &mut |_| {}).unwrap_err();
        let state: Vec<_> = items.iter().map(|i| read(&i.dst)).collect();
        let entries = std::fs::read_dir(root.join("dst")).unwrap().count();
        let _ = std::fs::remove_dir_all(&root);
        assert!(
            err.contains("a.exe") && err.contains("sha256 mismatch"),
            "{err}"
        );
        assert_eq!(
            state,
            [Some("old-a".to_string()), Some("old-b".to_string())]
        );
        assert_eq!(entries, 2);
        assert!(!ops.calls.iter().any(|c| c.starts_with("rename")));
        assert_eq!(ops.started, 1);
    }
}
