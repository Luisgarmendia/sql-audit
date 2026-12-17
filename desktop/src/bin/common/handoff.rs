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

/// The only argument the elevated copy receives.
pub const FLAG: &str = "--elevated-handoff=";
const FILE_PREFIX: &str = "sqlaudit-handoff-";

pub fn encode(args: &[String]) -> Vec<u8> {
    serde_json::to_vec(args).expect("a list of strings always serializes")
}

pub fn decode(bytes: &[u8]) -> Result<Vec<String>, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("invalid handoff data: {e}"))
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
    let mut last = io::Error::other("no handoff file name available");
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

/// Reads the handoff file and deletes it, even when its content is invalid.
/// Files that are not handoff files are neither read nor deleted.
pub fn take(path: &Path) -> Result<Vec<String>, String> {
    if !is_handoff_file(path) {
        return Err(format!("not a handoff file: {}", path.display()));
    }
    let read = std::fs::read(path);
    let removed = std::fs::remove_file(path);
    let bytes = read.map_err(|e| format!("cannot read handoff file: {e}"))?;
    let args = decode(&bytes)?;
    removed.map_err(|e| format!("cannot delete handoff file: {e}"))?;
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
