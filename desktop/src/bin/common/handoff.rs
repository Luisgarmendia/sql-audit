//! Hands the command-line arguments to the elevated copy of a setup binary
//! without putting any value (they may be passwords) on the command line.
//!
//! `ShellExecute "runas"` does not inherit the environment, so the parent writes
//! the arguments as JSON to a fresh temp file whose DACL only admits the owner,
//! Administrators and SYSTEM, and passes just `--elevated-handoff=<path>`. The
//! child reads the file and deletes it immediately.

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use sql_audit_desktop::i18n;

/// The only argument the elevated copy receives.
pub const FLAG: &str = "--elevated-handoff=";
const FILE_PREFIX: &str = "sqlaudit-handoff-";

pub fn encode(args: &[String]) -> Vec<u8> {
    serde_json::to_vec(args).expect("a list of strings always serializes")
}

pub fn decode(bytes: &[u8]) -> Result<Vec<String>, String> {
    serde_json::from_slice(bytes)
        .map_err(|e| i18n::t_fmt("handoff.invalid_data", &[("error", &e.to_string())]))
}

/// Quotes one argument per the MSVCRT / `CommandLineToArgvW` rules.
#[allow(dead_code)]
pub fn quote_arg(arg: &str) -> String {
    let mut out = String::from("\"");
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

#[cfg(windows)]
fn create_private(path: &Path) -> io::Result<File> {
    use std::ffi::c_void;
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;

    #[link(name = "advapi32")]
    extern "system" {
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl: *const u16,
            revision: u32,
            descriptor: *mut *mut c_void,
            size: *mut u32,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(mem: *mut c_void) -> *mut c_void;
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            attrs: *const SECURITY_ATTRIBUTES,
            disposition: u32,
            flags: u32,
            template: *mut c_void,
        ) -> *mut c_void;
    }
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const CREATE_NEW: u32 = 1;
    const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
    const SDDL_REVISION_1: u32 = 1;
    // Protected DACL: owner, Administrators and SYSTEM only (no inherited ACEs).
    let sddl: Vec<u16> = "D:P(A;;FA;;;OW)(A;;FA;;;BA)(A;;FA;;;SY)\0"
        .encode_utf16()
        .collect();
    let wide: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: plain Win32 calls on locally owned buffers; the descriptor is freed
    // with LocalFree and the file handle is handed to `File`, which closes it.
    unsafe {
        let mut descriptor: *mut c_void = std::ptr::null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let handle = CreateFileW(
            wide.as_ptr(),
            GENERIC_WRITE,
            0,
            &attrs,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        let err = io::Error::last_os_error();
        LocalFree(descriptor);
        if handle as isize == -1 {
            return Err(err);
        }
        Ok(File::from_raw_handle(handle))
    }
}

#[cfg(not(windows))]
fn create_private(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// Writes `args` to a new private file in `dir` and returns its path.
pub fn write(dir: &Path, args: &[String]) -> io::Result<PathBuf> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut last = io::Error::other(i18n::t("handoff.no_filename"));
    for attempt in 0..16u32 {
        let name = format!(
            "{FILE_PREFIX}{}-{nanos:x}-{attempt}.json",
            std::process::id()
        );
        let path = dir.join(name);
        match create_private(&path) {
            Ok(mut file) => {
                let written = file.write_all(&encode(args)).and_then(|_| file.flush());
                drop(file);
                if let Err(e) = written {
                    let _ = std::fs::remove_file(&path);
                    return Err(e);
                }
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => last = e,
            Err(e) => return Err(e),
        }
    }
    Err(last)
}

fn is_handoff_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with(FILE_PREFIX) && n.ends_with(".json"))
}

const ATTR_DIRECTORY: u32 = 0x10;
const ATTR_REPARSE_POINT: u32 = 0x400;

/// Rejects anything that is not a plain file (directories, symlinks, junctions).
#[cfg_attr(not(windows), allow(dead_code))]
fn reject_attrs(attrs: u32) -> Result<(), &'static str> {
    if attrs & ATTR_REPARSE_POINT != 0 {
        Err(i18n::t("handoff.reparse_point"))
    } else if attrs & ATTR_DIRECTORY != 0 {
        Err(i18n::t("handoff.is_directory"))
    } else {
        Ok(())
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::fs::File;
    use std::io;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use std::path::Path;
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;

    #[repr(C)]
    struct ByHandleFileInformation {
        attributes: u32,
        // creation, last access, last write: FILETIME (two u32 each)
        times: [u32; 6],
        volume_serial: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            attrs: *const SECURITY_ATTRIBUTES,
            disposition: u32,
            flags: u32,
            template: *mut c_void,
        ) -> *mut c_void;
        fn GetFileInformationByHandle(
            handle: *mut c_void,
            info: *mut ByHandleFileInformation,
        ) -> i32;
        fn SetFileInformationByHandle(
            handle: *mut c_void,
            class: i32,
            info: *const c_void,
            size: u32,
        ) -> i32;
        fn LocalFree(mem: *mut c_void) -> *mut c_void;
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn GetSecurityInfo(
            handle: *mut c_void,
            object_type: i32,
            info: u32,
            owner: *mut *mut c_void,
            group: *mut *mut c_void,
            dacl: *mut *mut c_void,
            sacl: *mut *mut c_void,
            descriptor: *mut *mut c_void,
        ) -> u32;
    }

    const GENERIC_READ: u32 = 0x8000_0000;
    const DELETE: u32 = 0x0001_0000;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_DISPOSITION_INFO: i32 = 4;
    const SE_FILE_OBJECT: i32 = 1;
    const OWNER_SECURITY_INFORMATION: u32 = 1;

    /// Opens `path` exclusively without following a final reparse point. Directories
    /// open too (backup semantics) so the attribute check, not an open error, rejects them.
    pub fn open(path: &Path) -> io::Result<File> {
        let wide: Vec<u16> = path
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide` is NUL-terminated and outlives the call; the handle is
        // owned by the returned `File`, which closes it.
        unsafe {
            let handle = CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | DELETE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
                std::ptr::null_mut(),
            );
            if handle as isize == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(File::from_raw_handle(handle))
        }
    }

    pub fn attributes(file: &File) -> io::Result<u32> {
        // SAFETY: the handle is valid for the life of `file`; the out struct is local.
        unsafe {
            let mut info: ByHandleFileInformation = std::mem::zeroed();
            if GetFileInformationByHandle(file.as_raw_handle(), &mut info) == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(info.attributes)
        }
    }

    /// Marks the open file for deletion when its handle closes.
    pub fn mark_delete(file: &File) -> io::Result<()> {
        // FILE_DISPOSITION_INFO { BOOLEAN DeleteFile }
        let delete: u8 = 1;
        // SAFETY: valid handle opened with DELETE access; the buffer is 1 byte as declared.
        let ok = unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FILE_DISPOSITION_INFO,
                &delete as *const u8 as *const c_void,
                1,
            )
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// True when the file's owner is the user of this process's token.
    pub fn owned_by_current_user(file: &File) -> bool {
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        use windows_sys::Win32::Security::{
            EqualSid, GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER,
        };
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        // SAFETY: plain Win32 calls on local buffers; the descriptor and token are released.
        unsafe {
            let mut owner: *mut c_void = std::ptr::null_mut();
            let mut descriptor: *mut c_void = std::ptr::null_mut();
            if GetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut descriptor,
            ) != 0
            {
                return false;
            }
            let mut mine = false;
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) != 0 {
                let mut needed = 0u32;
                GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed);
                if needed > 0 {
                    // u64 elements keep the buffer 8-byte aligned for TOKEN_USER.
                    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
                    if GetTokenInformation(
                        token,
                        TokenUser,
                        buf.as_mut_ptr() as *mut c_void,
                        needed,
                        &mut needed,
                    ) != 0
                    {
                        let user = &*(buf.as_ptr() as *const TOKEN_USER);
                        mine = EqualSid(user.User.Sid, owner) != 0;
                    }
                }
                CloseHandle(token);
            }
            LocalFree(descriptor);
            mine
        }
    }
}

/// Opens `path` once, rejects non-regular files, reads through the handle and
/// marks the same handle for deletion. Returns (read result, delete result); a
/// rejected path is neither read nor deleted.
#[cfg(windows)]
fn read_and_delete(path: &Path) -> (io::Result<Vec<u8>>, io::Result<()>) {
    use std::io::Read;
    let mut file = match win::open(path) {
        Ok(f) => f,
        Err(e) => return (Err(e), Ok(())),
    };
    match win::attributes(&file) {
        Ok(attrs) => {
            if let Err(why) = reject_attrs(attrs) {
                return (
                    Err(io::Error::new(io::ErrorKind::InvalidInput, why)),
                    Ok(()),
                );
            }
        }
        Err(e) => return (Err(e), Ok(())),
    }
    let mut bytes = Vec::new();
    let read = file.read_to_end(&mut bytes).map(|_| bytes);
    // The secret must not outlive this call, even when reading failed.
    let removed = win::mark_delete(&file);
    (read, removed)
}

#[cfg(not(windows))]
fn read_and_delete(path: &Path) -> (io::Result<Vec<u8>>, io::Result<()>) {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_file() => (std::fs::read(path), std::fs::remove_file(path)),
        Ok(_) => (
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                i18n::t("handoff.not_regular_file"),
            )),
            Ok(()),
        ),
        Err(e) => (Err(e), Ok(())),
    }
}

/// Deletes `<temp>/sqlaudit-handoff-*.json` files older than `max_age` that are
/// owned by the current user and are plain files. Best effort: errors are ignored
/// and links are never followed.
pub fn sweep_stale(dir: &Path, max_age: std::time::Duration) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if is_handoff_file(&path) && is_stale(&path, max_age) {
            delete_owned_file(&path);
        }
    }
}

fn is_stale(path: &Path, max_age: std::time::Duration) -> bool {
    std::fs::symlink_metadata(path)
        .ok()
        .filter(|m| m.file_type().is_file())
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age > max_age)
}

#[cfg(windows)]
fn delete_owned_file(path: &Path) {
    let Ok(file) = win::open(path) else {
        return;
    };
    let plain = win::attributes(&file).is_ok_and(|a| reject_attrs(a).is_ok());
    if plain && win::owned_by_current_user(&file) {
        let _ = win::mark_delete(&file);
    }
}

#[cfg(not(windows))]
fn delete_owned_file(path: &Path) {
    let _ = std::fs::remove_file(path);
}

/// Reads the handoff file and deletes it, even when its content is invalid.
/// Files that are not handoff files are neither read nor deleted, and reparse
/// points and directories are rejected without being followed.
pub fn take(path: &Path) -> Result<Vec<String>, String> {
    if !is_handoff_file(path) {
        return Err(i18n::t_fmt(
            "handoff.not_handoff_file",
            &[("path", &path.display().to_string())],
        ));
    }
    let (read, removed) = read_and_delete(path);
    let bytes = read.map_err(|e| {
        i18n::t_fmt("handoff.read_failed", &[("error", &e.to_string())])
    })?;
    let args = decode(&bytes)?;
    removed.map_err(|e| {
        i18n::t_fmt("handoff.delete_failed", &[("error", &e.to_string())])
    })?;
    Ok(args)
}

/// Expands `argv` when it is the single handoff flag; otherwise returns it unchanged.
pub fn resolve(argv: Vec<String>) -> Result<Vec<String>, String> {
    match argv.as_slice() {
        [one] => match one.strip_prefix(FLAG) {
            Some(path) => take(Path::new(path)),
            None => Ok(argv),
        },
        _ => Ok(argv),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tricky() -> Vec<String> {
        [
            "/quiet",
            "SQL_PASSWORD=pa\"ss\\\"w\\ord\\",
            "SQL_PASSWORD=trailing\\\\",
            "a b  c",
            "100%PATH% ^ & | < > ! ' $HOME `cmd`",
            "ünïcödé-密码-🔑",
            "",
            "\"",
            "\\\"",
            "x=\"quoted\"",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }

    /// Reference implementation of the `CommandLineToArgvW` argument rules.
    fn split_command_line(line: &str) -> Vec<String> {
        let chars: Vec<char> = line.chars().collect();
        let mut args = Vec::new();
        let mut i = 0;
        loop {
            while i < chars.len() && (chars[i] == ' ' || chars[i] == '\t') {
                i += 1;
            }
            if i >= chars.len() {
                return args;
            }
            let mut cur = String::new();
            let mut in_quotes = false;
            while i < chars.len() && (in_quotes || (chars[i] != ' ' && chars[i] != '\t')) {
                let mut backslashes = 0;
                while i < chars.len() && chars[i] == '\\' {
                    backslashes += 1;
                    i += 1;
                }
                if i < chars.len() && chars[i] == '"' {
                    cur.extend(std::iter::repeat_n('\\', backslashes / 2));
                    if backslashes % 2 == 1 {
                        cur.push('"');
                    } else {
                        in_quotes = !in_quotes;
                    }
                    i += 1;
                } else {
                    cur.extend(std::iter::repeat_n('\\', backslashes));
                    if i < chars.len() {
                        cur.push(chars[i]);
                        i += 1;
                    }
                }
            }
            args.push(cur);
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sqlaudit-handoff-test-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn encode_decode_round_trips_tricky_values() {
        assert_eq!(decode(&encode(&tricky())).unwrap(), tricky());
    }

    #[test]
    fn quote_arg_round_trips_through_argv_rules() {
        let line = tricky()
            .iter()
            .map(|a| quote_arg(a))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(split_command_line(&line), tricky());
    }

    #[test]
    fn write_then_take_round_trips_and_deletes_the_file() {
        let dir = scratch("roundtrip");
        let path = write(&dir, &tricky()).unwrap();
        assert!(path.is_file());
        assert_eq!(take(&path).unwrap(), tricky());
        assert!(!path.exists(), "handoff file must be deleted after read");
        assert!(take(&path).is_err(), "a second read finds nothing");
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn corrupt_handoff_is_still_deleted() {
        let dir = scratch("corrupt");
        let path = dir.join(format!("{FILE_PREFIX}corrupt.json"));
        std::fs::write(&path, b"not json").unwrap();
        assert!(take(&path).is_err());
        assert!(!path.exists());
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn foreign_files_are_never_read_or_deleted() {
        let dir = scratch("foreign");
        let path = dir.join("precious.json");
        std::fs::write(&path, b"[]").unwrap();
        assert!(take(&path).is_err());
        assert!(path.exists());
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn take_rejects_directories_and_links() {
        let dir = scratch("links");
        // A directory with a handoff-looking name is neither read nor removed.
        let fake_dir = dir.join(format!("{FILE_PREFIX}dir.json"));
        std::fs::create_dir(&fake_dir).unwrap();
        assert!(take(&fake_dir).is_err());
        assert!(fake_dir.is_dir());
        let _ = std::fs::remove_dir(&fake_dir);

        // A link to a valid handoff must not be followed; the target survives.
        let target = write(&dir, &tricky()).unwrap();
        let link = dir.join(format!("{FILE_PREFIX}link.json"));
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file(&target, &link).is_ok();
        #[cfg(not(windows))]
        let linked = std::os::unix::fs::symlink(&target, &link).is_ok();
        if linked {
            assert!(take(&link).is_err(), "a symlink must be rejected");
            assert!(target.exists(), "the link target must not be touched");
            let _ = std::fs::remove_file(&link);
        }

        #[cfg(windows)]
        {
            let junction_target = dir.join("jt");
            std::fs::create_dir(&junction_target).unwrap();
            let junction = dir.join(format!("{FILE_PREFIX}junction.json"));
            let made = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&junction)
                .arg(&junction_target)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            if made {
                assert!(take(&junction).is_err(), "a junction must be rejected");
                assert!(junction_target.is_dir());
                let _ = std::fs::remove_dir(&junction);
            }
            let _ = std::fs::remove_dir(&junction_target);
        }
        let _ = std::fs::remove_file(&target);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn reject_attrs_flags_reparse_points_and_directories() {
        assert!(reject_attrs(0x80).is_ok());
        assert!(reject_attrs(0x20).is_ok());
        assert!(reject_attrs(0x400).is_err());
        assert!(reject_attrs(0x10).is_err());
        assert!(reject_attrs(0x410).is_err());
    }

    #[test]
    fn sweep_deletes_only_old_matching_files() {
        use std::time::{Duration, SystemTime};
        let dir = scratch("sweep");
        let old_match = dir.join(format!("{FILE_PREFIX}old.json"));
        let new_match = dir.join(format!("{FILE_PREFIX}new.json"));
        let old_other = dir.join("other-old.json");
        let old_wrong_ext = dir.join(format!("{FILE_PREFIX}old.txt"));
        for f in [&old_match, &new_match, &old_other, &old_wrong_ext] {
            std::fs::write(f, b"[]").unwrap();
        }
        let old = SystemTime::now() - Duration::from_secs(3600);
        for f in [&old_match, &old_other, &old_wrong_ext] {
            std::fs::File::options()
                .write(true)
                .open(f)
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
        let old_dir = dir.join(format!("{FILE_PREFIX}olddir.json"));
        std::fs::create_dir(&old_dir).unwrap();
        sweep_stale(&dir, Duration::from_secs(600));
        assert!(!old_match.exists());
        assert!(new_match.exists());
        assert!(old_other.exists());
        assert!(old_wrong_ext.exists());
        assert!(old_dir.is_dir());
        for f in [&new_match, &old_other, &old_wrong_ext] {
            let _ = std::fs::remove_file(f);
        }
        let _ = std::fs::remove_dir(&old_dir);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn handoff_paths_are_unique() {
        let dir = scratch("unique");
        let a = write(&dir, &[]).unwrap();
        let b = write(&dir, &[]).unwrap();
        assert_ne!(a, b);
        let _ = take(&a);
        let _ = take(&b);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn resolve_expands_only_the_single_handoff_flag() {
        let dir = scratch("resolve");
        let path = write(&dir, &tricky()).unwrap();
        let flag = format!("{FLAG}{}", path.display());
        assert_eq!(resolve(vec![flag]).unwrap(), tricky());
        let plain = vec!["/quiet".to_string(), "A=b".to_string()];
        assert_eq!(resolve(plain.clone()).unwrap(), plain);
        assert_eq!(resolve(Vec::new()).unwrap(), Vec::<String>::new());
        let missing = vec![format!("{FLAG}{}", dir.join("nope.json").display())];
        assert!(resolve(missing).is_err());
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn handoff_command_line_carries_no_values() {
        let dir = scratch("cmdline");
        let path = write(&dir, &tricky()).unwrap();
        let line = quote_arg(&format!("{FLAG}{}", path.display()));
        assert!(!line.contains("ass"), "{line}");
        assert_eq!(
            split_command_line(&line),
            vec![format!("{FLAG}{}", path.display())]
        );
        let _ = take(&path);
        let _ = std::fs::remove_dir(&dir);
    }
}
