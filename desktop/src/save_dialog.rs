//! Pure state and path helpers for the "Save to…" download chooser.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickFolder {
    Downloads,
    Documents,
    Desktop,
}

impl QuickFolder {
    pub const ALL: [QuickFolder; 3] = [
        QuickFolder::Downloads,
        QuickFolder::Documents,
        QuickFolder::Desktop,
    ];

    pub fn label(self) -> &'static str {
        match self {
            QuickFolder::Downloads => "Descargas",
            QuickFolder::Documents => "Documentos",
            QuickFolder::Desktop => "Escritorio",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            QuickFolder::Downloads => "downloads",
            QuickFolder::Documents => "documents",
            QuickFolder::Desktop => "desktop",
        }
    }

    pub fn dir_name(self) -> &'static str {
        match self {
            QuickFolder::Downloads => "Downloads",
            QuickFolder::Documents => "Documents",
            QuickFolder::Desktop => "Desktop",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveRequest {
    pub folder: PathBuf,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveChooser {
    filename: String,
    folder: String,
    error: Option<String>,
}

impl SaveChooser {
    pub fn open(
        filename: impl Into<String>,
        last_folder: Option<&str>,
        default_folder: &Path,
    ) -> Self {
        let folder = match last_folder
            .map(str::trim)
            .filter(|folder| !folder.is_empty())
        {
            Some(folder) => folder.to_string(),
            None => default_folder.display().to_string(),
        };
        Self {
            filename: filename.into(),
            folder,
            error: None,
        }
    }

    pub fn filename(&self) -> &str {
        &self.filename
    }

    pub fn folder(&self) -> &str {
        &self.folder
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn preview(&self) -> String {
        preview_path(&self.folder, &self.filename)
    }

    pub fn push_char(&mut self, ch: char) {
        self.folder.push(ch);
        self.error = None;
    }

    pub fn push_text(&mut self, text: &str) {
        self.folder.push_str(text);
        self.error = None;
    }

    pub fn backspace(&mut self) {
        self.folder.pop();
        self.error = None;
    }

    pub fn select_quick(&mut self, home: Option<&Path>, quick: QuickFolder) {
        if let Some(home) = home {
            self.folder = quick_folder_path(home, quick).display().to_string();
            self.error = None;
        }
    }

    pub fn confirm(
        &mut self,
        save: impl FnOnce(&Path, &Path) -> Result<(), String>,
    ) -> Result<SaveRequest, String> {
        let folder_text = self.folder.trim();
        if folder_text.is_empty() {
            let message = "La ruta de la carpeta es obligatoria".to_string();
            self.error = Some(message.clone());
            return Err(message);
        }
        let folder = PathBuf::from(folder_text);
        let path = folder.join(&self.filename);
        match save(&folder, &path) {
            Ok(()) => {
                self.error = None;
                Ok(SaveRequest { folder, path })
            }
            Err(message) => {
                self.error = Some(message.clone());
                Err(message)
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct SavePrompt {
    chooser: Option<SaveChooser>,
}

impl SavePrompt {
    pub fn is_open(&self) -> bool {
        self.chooser.is_some()
    }

    pub fn chooser(&self) -> Option<&SaveChooser> {
        self.chooser.as_ref()
    }

    pub fn chooser_mut(&mut self) -> Option<&mut SaveChooser> {
        self.chooser.as_mut()
    }

    pub fn open(
        &mut self,
        filename: impl Into<String>,
        last_folder: Option<&str>,
        default_folder: &Path,
    ) {
        self.chooser = Some(SaveChooser::open(filename, last_folder, default_folder));
    }

    pub fn cancel(&mut self) -> bool {
        self.chooser.take().is_some()
    }

    pub fn confirm(
        &mut self,
        save: impl FnOnce(&Path, &Path) -> Result<(), String>,
    ) -> Option<Result<SaveRequest, String>> {
        let chooser = self.chooser.as_mut()?;
        let result = chooser.confirm(save);
        if result.is_ok() {
            self.chooser = None;
        }
        Some(result)
    }
}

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

pub fn quick_folder_path(home: &Path, folder: QuickFolder) -> PathBuf {
    home.join(folder.dir_name())
}

pub fn join_preview(folder: &str, filename: &str) -> PathBuf {
    let folder = folder.trim();
    if folder.is_empty() {
        PathBuf::from(filename)
    } else {
        Path::new(folder).join(filename)
    }
}

pub fn preview_path(folder: &str, filename: &str) -> String {
    join_preview(folder, filename).display().to_string()
}

pub fn folder_issue(
    folder: &str,
    exists: impl Fn(&Path) -> bool,
    is_dir: impl Fn(&Path) -> bool,
    is_writable: impl Fn(&Path) -> bool,
) -> Option<String> {
    let folder = folder.trim();
    if folder.is_empty() {
        return Some("Introduce una ruta de carpeta".to_string());
    }
    let path = Path::new(folder);
    if !exists(path) {
        return Some("la carpeta no existe — Guardar la creará".to_string());
    }
    if !is_dir(path) {
        return Some("la ruta no es una carpeta".to_string());
    }
    if !is_writable(path) {
        return Some("la carpeta no tiene permiso de escritura".to_string());
    }
    None
}

pub fn current_home() -> Option<PathBuf> {
    home_folder(|name| std::env::var(name).ok())
}

pub fn current_default_save_folder() -> PathBuf {
    let home = current_home();
    default_save_folder(home.as_deref(), |path| path.is_dir())
}

pub fn current_folder_issue(folder: &str) -> Option<String> {
    folder_issue(
        folder,
        |path| path.exists(),
        |path| path.is_dir(),
        |path| path.is_dir() && !std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_folder_prefers_downloads_else_home() {
        let home = Path::new("/home/u");
        let downloads = home.join("Downloads");
        assert_eq!(
            default_save_folder(Some(home), |path| path == downloads),
            downloads
        );
        assert_eq!(
            default_save_folder(Some(home), |_| false),
            home.to_path_buf()
        );
        assert_eq!(default_save_folder(None, |_| true), PathBuf::from("."));
    }

    #[test]
    fn home_folder_prefers_userprofile_then_home() {
        let env = |name: &str| match name {
            "USERPROFILE" => Some("C:\\Users\\u".to_string()),
            "HOME" => Some("/home/u".to_string()),
            _ => None,
        };
        assert_eq!(home_folder(env), Some(PathBuf::from("C:\\Users\\u")));
        let env = |name: &str| match name {
            "USERPROFILE" => Some("  ".to_string()),
            "HOME" => Some("/home/u".to_string()),
            _ => None,
        };
        assert_eq!(home_folder(env), Some(PathBuf::from("/home/u")));
        assert_eq!(home_folder(|_| None), None);
    }

    #[test]
    fn quick_folders_resolve_under_home() {
        let home = Path::new("/home/u");
        for quick in QuickFolder::ALL {
            assert_eq!(quick_folder_path(home, quick), home.join(quick.dir_name()));
        }
        assert_eq!(QuickFolder::Downloads.label(), "Descargas");
        assert_eq!(QuickFolder::Documents.label(), "Documentos");
        assert_eq!(QuickFolder::Desktop.label(), "Escritorio");
        assert_eq!(QuickFolder::Downloads.dir_name(), "Downloads");
        assert_eq!(QuickFolder::Documents.dir_name(), "Documents");
        assert_eq!(QuickFolder::Desktop.dir_name(), "Desktop");
    }

    #[test]
    fn preview_joins_folder_and_filename_and_trims() {
        let folder = Path::new("/home/u").join("out");
        let folder_text = format!(" {}  ", folder.display());
        let preview = preview_path(&folder_text, "sqlaudit-sql-01-verify.sql");
        assert_eq!(
            preview,
            folder
                .join("sqlaudit-sql-01-verify.sql")
                .display()
                .to_string()
        );
        assert_eq!(preview_path("  ", "file.sql"), "file.sql");
        assert_eq!(
            join_preview("/home/u/Downloads/", "x.sql"),
            Path::new("/home/u/Downloads").join("x.sql")
        );
    }

    #[test]
    fn folder_issue_checks_empty_missing_not_dir_and_unwritable() {
        assert_eq!(
            folder_issue("  ", |_| true, |_| true, |_| true),
            Some("Introduce una ruta de carpeta".to_string())
        );
        assert_eq!(
            folder_issue("missing", |_| false, |_| false, |_| false),
            Some("la carpeta no existe — Guardar la creará".to_string())
        );
        assert_eq!(
            folder_issue("file", |_| true, |_| false, |_| false),
            Some("la ruta no es una carpeta".to_string())
        );
        assert_eq!(
            folder_issue("readonly", |_| true, |_| true, |_| false),
            Some("la carpeta no tiene permiso de escritura".to_string())
        );
        assert_eq!(folder_issue("ok", |_| true, |_| true, |_| true), None);
    }

    #[test]
    fn chooser_open_prefills_last_used_or_default() {
        let chooser = SaveChooser::open("a.sql", Some(" /old/place "), Path::new("/default"));
        assert_eq!(chooser.folder(), "/old/place");
        assert_eq!(chooser.filename(), "a.sql");
        assert_eq!(chooser.error(), None);
        assert_eq!(chooser.preview(), preview_path("/old/place", "a.sql"));

        let chooser = SaveChooser::open("a.sql", Some("  "), Path::new("/default"));
        assert_eq!(chooser.folder(), "/default");
        let chooser = SaveChooser::open("a.sql", None, Path::new("/default"));
        assert_eq!(chooser.folder(), "/default");
    }

    #[test]
    fn chooser_edits_quick_folders_and_errors() {
        let home = Path::new("/home/u");
        let mut chooser = SaveChooser::open("a.sql", None, Path::new("/default"));
        assert!(chooser.confirm(|_, _| Err("boom".to_string())).is_err());
        assert_eq!(chooser.error(), Some("boom"));
        chooser.select_quick(Some(home), QuickFolder::Documents);
        assert_eq!(
            chooser.folder(),
            home.join("Documents").display().to_string()
        );
        assert_eq!(chooser.error(), None);
        assert!(chooser
            .preview()
            .ends_with(&format!("{}a.sql", std::path::MAIN_SEPARATOR)));
        let mut edits = SaveChooser::open("a.sql", Some("abc"), Path::new("/default"));
        edits.backspace();
        edits.push_char('X');
        edits.push_text("yz");
        assert_eq!(edits.folder(), "abXyz");
        edits.select_quick(None, QuickFolder::Desktop);
        assert_eq!(edits.folder(), "abXyz");
    }

    #[test]
    fn chooser_confirm_returns_request_and_records_failures() {
        let mut chooser = SaveChooser::open("a.sql", Some("/target"), Path::new("/default"));
        let result = chooser.confirm(|folder, path| {
            assert_eq!(folder, Path::new("/target"));
            assert_eq!(path, Path::new("/target").join("a.sql"));
            Ok(())
        });
        let request = result.unwrap();
        assert_eq!(request.folder, PathBuf::from("/target"));
        assert_eq!(request.path, PathBuf::from("/target").join("a.sql"));
        assert_eq!(chooser.error(), None);

        let mut chooser = SaveChooser::open("a.sql", Some("/target"), Path::new("/default"));
        let result = chooser.confirm(|_, _| Err("Could not create folder".to_string()));
        assert_eq!(result.unwrap_err(), "Could not create folder");
        assert_eq!(chooser.error(), Some("Could not create folder"));
        assert_eq!(chooser.folder(), "/target");

        let mut chooser = SaveChooser::open("a.sql", Some("  "), Path::new(""));
        let result = chooser.confirm(|_, _| panic!("should not create with blank folder"));
        assert_eq!(result.unwrap_err(), "La ruta de la carpeta es obligatoria");
        assert_eq!(
            chooser.error(),
            Some("La ruta de la carpeta es obligatoria")
        );
    }

    #[test]
    fn prompt_open_cancel_and_confirm_transitions() {
        let mut prompt = SavePrompt::default();
        assert!(!prompt.is_open());
        prompt.open("a.sql", Some("/target"), Path::new("/default"));
        assert!(prompt.is_open());
        assert_eq!(prompt.chooser().unwrap().folder(), "/target");
        assert!(prompt.cancel());
        assert!(!prompt.is_open());
        assert!(!prompt.cancel());

        prompt.open("a.sql", Some("/target"), Path::new("/default"));
        let refused = prompt
            .confirm(|_, _| Err("nope".to_string()))
            .unwrap()
            .unwrap_err();
        assert_eq!(refused, "nope");
        assert!(prompt.is_open());
        assert_eq!(prompt.chooser().unwrap().error(), Some("nope"));

        let request = prompt
            .confirm(|folder, _| {
                assert_eq!(folder, Path::new("/target"));
                Ok(())
            })
            .unwrap()
            .unwrap();
        assert_eq!(request.path, Path::new("/target").join("a.sql"));
        assert!(!prompt.is_open());
        assert!(prompt.confirm(|_, _| Ok(())).is_none());
    }
}
