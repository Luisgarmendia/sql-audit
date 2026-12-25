//! Encrypted backup passphrase form. Pure state: no GPUI types, so it is unit
//! tested. The passphrase lives only in this struct until the request is made.

use serde_json::{json, Value};

use crate::i18n;
use crate::inputs::{KeyOutcome, MiniField, MiniForm};

pub const MIN_PASSPHRASE_CHARS: usize = 12;
pub const PASSPHRASE: usize = 0;
pub const CONFIRM: usize = 1;
pub fn warning() -> &'static str {
    i18n::t("backup.warning")
}
const SERVER_SHORT: &str = "passphrase must be at least 12 characters";

/// Overwrites the string's bytes with zeros before emptying it.
pub fn wipe(text: &mut String) {
    // SAFETY: zero bytes are valid UTF-8, so the string stays valid.
    unsafe { text.as_bytes_mut().fill(0) };
    text.clear();
}

/// Checks length (>= 12 characters) and that both entries match.
pub fn validate(passphrase: &str, confirm: &str) -> Result<(), String> {
    if passphrase.chars().count() < MIN_PASSPHRASE_CHARS {
        return Err(i18n::t("backup.short_message").to_string());
    }
    if passphrase != confirm {
        return Err(i18n::t("backup.mismatch_message").to_string());
    }
    Ok(())
}

/// Body of `POST /api/backup`.
pub fn request_body(passphrase: &str) -> Value {
    json!({ "passphrase": passphrase })
}

/// Maps the control plane's 400 to localized text; any other error stays raw.
pub fn map_error(message: &str) -> String {
    if message.contains("HTTP 400") && message.contains(SERVER_SHORT) {
        i18n::t("backup.short_message").to_string()
    } else {
        message.to_string()
    }
}

/// Filename from a `Content-Disposition: attachment; filename="..."` header.
pub fn filename_from_disposition(header: &str) -> Option<String> {
    header.split(';').skip(1).find_map(|part| {
        let (name, value) = part.split_once('=')?;
        if !name.trim().eq_ignore_ascii_case("filename") {
            return None;
        }
        let value = value.trim().trim_matches('"');
        let safe = !value.is_empty() && !value.contains(['/', '\\']) && value != "..";
        safe.then(|| value.to_string())
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyAction {
    Ignored,
    Changed,
    /// Both entries valid; continue to the save-to dialog.
    Ready,
    Cancel,
}

#[derive(Debug)]
pub struct BackupForm {
    pub form: MiniForm,
    pub error: Option<String>,
    /// True while the save-to dialog or the request is pending.
    pub locked: bool,
}

impl Default for BackupForm {
    fn default() -> Self {
        Self::new()
    }
}

impl BackupForm {
    pub fn new() -> Self {
        Self {
            form: MiniForm::new(vec![
                MiniField::text(i18n::t("backup.field_passphrase"), "").secret(),
                MiniField::text(i18n::t("backup.field_confirm"), "").secret(),
            ]),
            error: None,
            locked: false,
        }
    }

    pub fn handle_key(
        &mut self,
        key: &str,
        shift: bool,
        primary: bool,
        alt: bool,
        paste: impl FnOnce() -> Option<String>,
    ) -> KeyAction {
        match self.form.handle_key(key, shift, primary, alt, paste) {
            KeyOutcome::Ignored => KeyAction::Ignored,
            KeyOutcome::Cancel => KeyAction::Cancel,
            KeyOutcome::Edited | KeyOutcome::Moved => {
                self.error = None;
                KeyAction::Changed
            }
            KeyOutcome::Submit => {
                match validate(self.form.value(PASSPHRASE), self.form.value(CONFIRM)) {
                    Ok(()) => {
                        self.error = None;
                        self.locked = true;
                        KeyAction::Ready
                    }
                    Err(message) => {
                        self.error = Some(message);
                        KeyAction::Changed
                    }
                }
            }
        }
    }

    /// Typing in a text field drops the last error.
    pub fn edited(&mut self) {
        self.error = None;
    }

    /// Moves the passphrase out and zeroes everything left in the form.
    pub fn take_passphrase(&mut self) -> String {
        let passphrase = std::mem::take(&mut self.form.fields[PASSPHRASE].value);
        self.clear();
        passphrase
    }

    pub fn clear(&mut self) {
        for field in &mut self.form.fields {
            wipe(&mut field.value);
            field.edit.reset();
        }
    }
}

impl Drop for BackupForm {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_text(form: &mut BackupForm, text: &str) {
        let active = form.form.active;
        if form.form.fields[active].editor().insert(text) {
            form.edited();
        }
    }

    fn press(form: &mut BackupForm, key: &str) -> KeyAction {
        form.handle_key(key, false, false, false, || None)
    }

    #[test]
    fn body_has_only_the_passphrase() {
        assert_eq!(
            request_body("abc 123 ñ"),
            serde_json::json!({"passphrase": "abc 123 ñ"})
        );
    }

    #[test]
    fn validation_rules() {
        assert_eq!(
            validate("short", "short"),
            Err("La contraseña debe tener al menos 12 caracteres".to_string())
        );
        assert_eq!(
            validate("elevenchars", "elevenchars"),
            Err("La contraseña debe tener al menos 12 caracteres".to_string())
        );
        assert_eq!(
            validate("twelve-chars", "twelve-charz"),
            Err("Las contraseñas no coinciden".to_string())
        );
        assert_eq!(validate("twelve-chars", "twelve-chars"), Ok(()));
        assert_eq!(
            validate("ñandú-ñandú", "ñandú-ñandú"),
            Err("La contraseña debe tener al menos 12 caracteres".to_string())
        );
        assert_eq!(validate("ñandú-ñandú1", "ñandú-ñandú1"), Ok(()));
    }

    #[test]
    fn server_400_is_mapped_and_others_stay_raw() {
        let raw = "El plano de control devolvió HTTP 400 para /api/backup: passphrase must be at least 12 characters";
        assert_eq!(map_error(raw), "La contraseña debe tener al menos 12 caracteres");
        let other = "El plano de control devolvió HTTP 500 para /api/backup: boom";
        assert_eq!(map_error(other), other);
    }

    #[test]
    fn filename_is_parsed_from_content_disposition() {
        assert_eq!(
            filename_from_disposition(
                "attachment; filename=\"sqlaudit-backup-20260305-143010.sqlbackup\""
            )
            .as_deref(),
            Some("sqlaudit-backup-20260305-143010.sqlbackup")
        );
        assert_eq!(
            filename_from_disposition("attachment; filename=a.sqlbackup").as_deref(),
            Some("a.sqlbackup")
        );
        assert_eq!(filename_from_disposition("attachment"), None);
        assert_eq!(
            filename_from_disposition("attachment; filename=\"../evil\""),
            None
        );
    }

    #[test]
    fn enter_validates_then_is_ready_and_tab_moves() {
        let mut form = BackupForm::new();
        assert_eq!(press(&mut form, "enter"), KeyAction::Changed);
        assert_eq!(
            form.error.as_deref(),
            Some("La contraseña debe tener al menos 12 caracteres")
        );
        assert!(!form.locked);
        type_text(&mut form, "twelve-chars");
        assert_eq!(form.error, None);
        assert_eq!(press(&mut form, "tab"), KeyAction::Changed);
        assert_eq!(form.form.active, CONFIRM);
        type_text(&mut form, "twelve-charz");
        press(&mut form, "enter");
        assert_eq!(
            form.error.as_deref(),
            Some("Las contraseñas no coinciden")
        );
        let active = form.form.active;
        form.form.fields[active]
            .editor()
            .run(crate::text_edit::Cmd::Backspace, || None);
        type_text(&mut form, "s");
        assert_eq!(press(&mut form, "enter"), KeyAction::Ready);
        assert!(form.locked);
        assert_eq!(press(&mut form, "escape"), KeyAction::Cancel);
    }

    #[test]
    fn altgr_characters_are_typed() {
        let mut form = BackupForm::new();
        // AltGr arrives as Ctrl+Alt; the app maps it to (false, false) and the
        // character itself comes through the platform text path.
        let (primary, alt) = crate::inputs::typing_modifiers("2", Some("@"), true, false, true);
        assert_eq!(
            form.handle_key("2", false, primary, alt, || None),
            KeyAction::Ignored
        );
        type_text(&mut form, "@");
        assert_eq!(form.form.value(PASSPHRASE), "@");
    }

    #[test]
    fn state_is_cleared_after_taking_the_passphrase() {
        let mut form = BackupForm::new();
        type_text(&mut form, "twelve-chars");
        press(&mut form, "tab");
        type_text(&mut form, "twelve-chars");
        let passphrase = form.take_passphrase();
        assert_eq!(passphrase, "twelve-chars");
        assert_eq!(form.form.value(PASSPHRASE), "");
        assert_eq!(form.form.value(CONFIRM), "");
        let mut copy = passphrase;
        wipe(&mut copy);
        assert!(copy.is_empty());
    }

    #[test]
    fn warning_keeps_spanish_and_provides_english() {
        let entry = |table: &'static [(&'static str, &'static str)],
                     key: &str|
         -> Option<&'static str> {
            table
                .iter()
                .find(|(entry_key, _)| *entry_key == key)
                .map(|(_, value)| *value)
        };
        assert_eq!(
            entry(i18n::tables::backup::ES, "backup.warning"),
            Some("Sin esta contraseña la copia no se puede restaurar. No la guardamos en ningún lado.")
        );
        assert_eq!(
            entry(i18n::tables::backup::EN, "backup.warning"),
            Some("Without this passphrase the backup cannot be restored. We never store it anywhere.")
        );
        assert_eq!(
            warning(),
            "Sin esta contraseña la copia no se puede restaurar. No la guardamos en ningún lado."
        );
    }
}
