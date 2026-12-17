//! Pure helpers for the native "Save as…" dialog: initial folder, suggested
//! name, expected extension and the remembered last-used folder.

use std::path::{Path, PathBuf};

pub fn home_folder(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    env("USERPROFILE")
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| {
            env("HOME")
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        })
        .map(PathBuf::from)
}

pub fn default_save_folder(home: Option<&Path>, is_dir: impl Fn(&Path) -> bool) -> PathBuf {
    match home {
        Some(home) => {
            let downloads = home.join("Downloads");
            if is_dir(&downloads) {
                downloads
            } else {
                home.to_path_buf()
            }
        }
        None => PathBuf::from("."),
    }
}

/// Folder the dialog opens in: the last folder used this session if it still
/// exists, otherwise Downloads (or home).
pub fn initial_folder(
    last: Option<&Path>,
    default: impl FnOnce() -> PathBuf,
    is_dir: impl Fn(&Path) -> bool,
) -> PathBuf {
    match last {
        Some(last) if is_dir(last) => last.to_path_buf(),
        _ => default(),
    }
}

pub fn current_initial_folder(last: Option<&Path>) -> PathBuf {
    initial_folder(
        last,
        || {
            let home = home_folder(|name| std::env::var(name).ok());
            default_save_folder(home.as_deref(), |path| path.is_dir())
        },
        |path| path.is_dir(),
    )
}

/// Extension (without dot) of the suggested file name, if any.
pub fn expected_extension(suggested: &str) -> Option<&str> {
    Path::new(suggested)
        .extension()
        .and_then(|ext| ext.to_str())
        .filter(|ext| !ext.is_empty())
}

/// Appends the expected extension when the user typed a name without one.
pub fn ensure_extension(path: PathBuf, expected: Option<&str>) -> PathBuf {
    let Some(expected) = expected else {
        return path;
    };
    if path.extension().is_some() {
        return path;
    }
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    if name.is_empty() {
        return path;
    }
    name.push(".");
    name.push(expected);
    path.with_file_name(name)
}

/// Folder to remember after saving to `path`.
pub fn folder_of(path: &Path) -> Option<PathBuf> {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_folder_prefers_downloads_else_home() {
        let home = PathBuf::from("/home/u");
        assert_eq!(
            default_save_folder(Some(&home), |p| p.ends_with("Downloads")),
            home.join("Downloads")
        );
        assert_eq!(default_save_folder(Some(&home), |_| false), home);
        assert_eq!(default_save_folder(None, |_| true), PathBuf::from("."));
    }

    #[test]
    fn home_folder_prefers_userprofile_then_home() {
        let env = |name: &str| match name {
            "USERPROFILE" => Some(" C:\\Users\\a ".to_string()),
            "HOME" => Some("/home/a".to_string()),
            _ => None,
        };
        assert_eq!(home_folder(env), Some(PathBuf::from("C:\\Users\\a")));
        let only_home = |name: &str| (name == "HOME").then(|| "/home/a".to_string());
        assert_eq!(home_folder(only_home), Some(PathBuf::from("/home/a")));
        assert_eq!(home_folder(|_| None), None);
    }

    #[test]
    fn initial_folder_uses_last_when_it_exists() {
        let last = PathBuf::from("/data/out");
        let default = || PathBuf::from("/home/u/Downloads");
        assert_eq!(initial_folder(Some(&last), default, |_| true), last);
        assert_eq!(
            initial_folder(Some(&last), default, |_| false),
            PathBuf::from("/home/u/Downloads")
        );
        assert_eq!(
            initial_folder(None, default, |_| true),
            PathBuf::from("/home/u/Downloads")
        );
    }

    #[test]
    fn expected_extension_comes_from_suggested_name() {
        assert_eq!(
            expected_extension("sqlaudit-backup-20260305-143010.sqlbackup"),
            Some("sqlbackup")
        );
        assert_eq!(expected_extension("a-setup.exe"), Some("exe"));
        assert_eq!(expected_extension("noext"), None);
    }

    #[test]
    fn ensure_extension_appends_only_when_missing() {
        assert_eq!(
            ensure_extension(PathBuf::from("/o/backup"), Some("sqlbackup")),
            PathBuf::from("/o/backup.sqlbackup")
        );
        assert_eq!(
            ensure_extension(PathBuf::from("/o/backup.bak"), Some("sqlbackup")),
            PathBuf::from("/o/backup.bak")
        );
        assert_eq!(
            ensure_extension(PathBuf::from("/o/backup"), None),
            PathBuf::from("/o/backup")
        );
        assert_eq!(
            ensure_extension(PathBuf::from("/o/v1.2/script"), Some("sql")),
            PathBuf::from("/o/v1.2/script.sql")
        );
    }

    #[test]
    fn folder_of_returns_parent_or_none() {
        assert_eq!(
            folder_of(Path::new("/o/x/file.sql")),
            Some(PathBuf::from("/o/x"))
        );
        assert_eq!(folder_of(Path::new("file.sql")), None);
    }
}
