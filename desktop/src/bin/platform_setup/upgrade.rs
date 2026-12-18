//! All-or-nothing replacement of the installed payload files during an upgrade.
//!
//! Process waiting, copying, renaming, sleeping and service start go through [`Ops`] so the
//! sequence is testable in a temp dir without real processes or services.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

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
            on_line(format!(
                "[WARN] sql-audit-desktop.exe still running after {}s",
                WAIT_LIMIT.as_secs()
            ));
            return Ok(());
        }
        ops.sleep(delay);
        waited += delay;
        delay = (delay * 2).min(MAX_DELAY);
    }
    on_line("[OK] sql-audit-desktop.exe has exited".to_string());
    Ok(())
}

/// Runs `f`, retrying a sharing violation or access denied with backoff for at most [`WAIT_LIMIT`].
fn retry<T>(ops: &mut dyn Ops, mut f: impl FnMut(&mut dyn Ops) -> io::Result<T>) -> io::Result<T> {
    let mut waited = Duration::ZERO;
    let mut delay = FIRST_DELAY;
    loop {
        match f(ops) {
            Err(e) if is_locked(&e) && waited < WAIT_LIMIT => {
                ops.sleep(delay);
                waited += delay;
                delay = (delay * 2).min(MAX_DELAY);
            }
            other => return other,
        }
    }
}

/// Moves `from` onto `dst`. A destination that stays locked is renamed aside to
/// `<name>.old` first.
fn place(
    ops: &mut dyn Ops,
    from: &Path,
    dst: &Path,
    on_line: &mut dyn FnMut(String),
) -> io::Result<()> {
    match retry(ops, |o| o.rename(from, dst)) {
        Err(e) if is_locked(&e) => {
            let aside = with_suffix(dst, ".old");
            let _ = std::fs::remove_file(&aside);
            retry(ops, |o| o.rename(dst, &aside))?;
            on_line(format!(
                "[WARN] {} is locked; renamed aside to {}",
                dst.display(),
                aside.display()
            ));
            if let Err(e) = retry(ops, |o| o.rename(from, dst)) {
                // Never leave the destination name empty: put the original back.
                return Err(match retry(ops, |o| o.rename(&aside, dst)) {
                    Ok(()) => e,
                    Err(r) => io::Error::other(format!(
                        "{e}; the original is left at {} ({r})",
                        aside.display()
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
    let expected =
        sha256_file(&item.src).map_err(|e| format!("cannot read {}: {e}", item.src.display()))?;
    retry(ops, |o| o.copy(&item.src, tmp))
        .map_err(|e| format!("cannot copy {}: {e}", name(&item.dst)))?;
    let actual = sha256_file(tmp).map_err(|e| format!("cannot verify {}: {e}", name(&item.dst)))?;
    if actual != expected {
        return Err(format!(
            "cannot install {}: sha256 mismatch of the temporary copy (expected {expected}, got {actual})",
            name(&item.dst)
        ));
    }
    on_line(format!("[OK] staged {} (sha256 {expected})", tmp.display()));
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
            Ok(()) => on_line("[OK] previous service started again".to_string()),
            Err(e) => on_line(format!("[WARN] cannot start the previous service: {e}")),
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
                on_line(format!("[OK] replaced {}", item.dst.display()));
                done.push(Replaced {
                    dst: item.dst.clone(),
                    backup,
                });
            }
            Err(e) => {
                let msg = format!("cannot replace {}: {e}", item.dst.display());
                on_line(format!("[FAIL] {msg}"));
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
    if let Err(e) = place(ops, tmp, dst, on_line) {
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
            Some(b) => place(ops, b, &r.dst, on_line).or_else(|first| {
                retry(ops, |o| o.copy(b, &r.dst))
                    .map(|_| remove_quiet(b))
                    .map_err(|e| format!("{first}; copy: {e}"))
                    .map_err(io::Error::other)
            }),
            None => std::fs::remove_file(&r.dst),
        };
        match restored {
            Ok(()) => {
                remove_quiet(&aside);
                on_line(format!("[OK] restored {}", r.dst.display()));
            }
            Err(e) => {
                let kept = match &r.backup {
                    Some(b) if aside.exists() => format!(
                        "; kept {} (the original is also at {})",
                        b.display(),
                        aside.display()
                    ),
                    Some(b) => format!("; kept {} as the only remaining copy", b.display()),
                    None => String::new(),
                };
                let msg = format!("could not restore {}: {e}{kept}", r.dst.display());
                on_line(format!("[FAIL] {msg}"));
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
            if to.exists() && self.locked_while_exists.contains(&n) {
                return Err(self.lock_err());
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
        assert!(ops.slept >= WAIT_LIMIT && ops.slept < WAIT_LIMIT + MAX_DELAY);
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
