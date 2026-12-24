//! Keyboard-driven single-line input forms shared by the Noise rule form and
//! the SQL script option form. Pure state: no GPUI types, so it is unit tested.
//! Text editing itself (caret, selection, clipboard, history) lives in
//! [`crate::text_edit`]; this module owns the field list, focus order and the
//! non-text keys.

use crate::text_edit::{EditOpts, EditState};

/// One editable line: free text, or a choice cycled with ←/→/Space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MiniField {
    pub label: String,
    pub value: String,
    pub hint: String,
    pub choices: Vec<String>,
    pub edit: EditState,
    pub opts: EditOpts,
}

impl MiniField {
    pub fn text(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            hint: String::new(),
            choices: Vec::new(),
            edit: EditState::default(),
            opts: EditOpts::default(),
        }
    }

    pub fn choice(label: impl Into<String>, value: &str, choices: Vec<String>) -> Self {
        let value = if choices.iter().any(|choice| choice == value) {
            value.to_string()
        } else {
            choices.first().cloned().unwrap_or_default()
        };
        Self {
            label: label.into(),
            value,
            hint: String::new(),
            choices,
            edit: EditState::default(),
            opts: EditOpts::default(),
        }
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }

    /// Masked, not copyable, no undo history.
    pub fn secret(mut self) -> Self {
        self.opts.secret = true;
        self
    }

    /// Several lines: Enter inserts a line break, Up/Down move between lines.
    pub fn multiline(mut self) -> Self {
        self.opts.multiline = true;
        self.opts.normalize_newlines = true;
        self
    }

    /// Digits only, at most `max` of them.
    pub fn digits(mut self, max: usize) -> Self {
        self.opts.digits_only = true;
        self.opts.max_chars = Some(max);
        self
    }

    pub fn is_choice(&self) -> bool {
        !self.choices.is_empty()
    }

    /// A choice with a single option: shown, never edited.
    pub fn is_fixed(&self) -> bool {
        self.choices.len() == 1
    }

    /// Replaces the value (loading saved settings, reverting): caret to the
    /// end, history dropped.
    pub fn set_value(&mut self, value: impl Into<String>) {
        self.value = value.into();
        self.edit.reset();
    }

    #[cfg(test)]
    pub fn editor(&mut self) -> crate::text_edit::Editor<'_> {
        crate::text_edit::Editor::new(&mut self.value, &mut self.edit, self.opts)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyOutcome {
    Ignored,
    /// A value changed.
    Edited,
    /// The active field changed (value untouched).
    Moved,
    Submit,
    Cancel,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MiniForm {
    pub fields: Vec<MiniField>,
    pub active: usize,
}

impl MiniForm {
    pub fn new(fields: Vec<MiniField>) -> Self {
        Self { fields, active: 0 }
    }

    pub fn value(&self, index: usize) -> &str {
        self.fields
            .get(index)
            .map(|field| field.value.as_str())
            .unwrap_or("")
    }

    pub fn set_active(&mut self, index: usize) {
        if index < self.fields.len() {
            self.active = index;
        }
    }

    /// Moves the focus, passing over the fields that cannot be edited.
    pub fn move_active(&mut self, delta: isize) {
        let len = self.fields.len() as isize;
        let mut next = self.active as isize;
        for _ in 0..len {
            next = (next + delta).rem_euclid(len);
            if !self.fields[next as usize].is_fixed() {
                self.active = next as usize;
                return;
            }
        }
    }

    pub fn cycle_choice(&mut self, index: usize, delta: isize) -> bool {
        let Some(field) = self.fields.get_mut(index) else {
            return false;
        };
        if field.choices.is_empty() {
            return false;
        }
        let len = field.choices.len() as isize;
        let current = field
            .choices
            .iter()
            .position(|choice| choice == &field.value)
            .unwrap_or(0) as isize;
        field.value = field.choices[(((current + delta) % len + len) % len) as usize].clone();
        true
    }

    /// Handles one key press that is not text editing: Enter, Esc, Tab, the
    /// arrows and Space on choices, and Ctrl/Cmd+V on a choice (`paste` is only
    /// consulted then). Typing, caret movement, selection, deletion and the
    /// clipboard of a text field go through [`crate::text_edit`].
    pub fn handle_key(
        &mut self,
        key: &str,
        shift: bool,
        primary: bool,
        alt: bool,
        paste: impl FnOnce() -> Option<String>,
    ) -> KeyOutcome {
        match key {
            "escape" => return KeyOutcome::Cancel,
            "enter" => return KeyOutcome::Submit,
            _ => {}
        }
        if self.fields.is_empty() {
            return KeyOutcome::Ignored;
        }
        let index = self.active.min(self.fields.len() - 1);
        if primary && key.eq_ignore_ascii_case("v") {
            let field = &mut self.fields[index];
            if !field.is_choice() {
                return KeyOutcome::Ignored;
            }
            let Some(text) = paste() else {
                return KeyOutcome::Ignored;
            };
            let line = text.lines().next().unwrap_or("").trim_end().to_string();
            return match field
                .choices
                .iter()
                .find(|choice| choice.eq_ignore_ascii_case(line.trim()))
            {
                Some(choice) => {
                    field.value = choice.clone();
                    KeyOutcome::Edited
                }
                None => KeyOutcome::Ignored,
            };
        }
        if primary || alt {
            return KeyOutcome::Ignored;
        }
        match key {
            "tab" if shift => {
                self.move_active(-1);
                KeyOutcome::Moved
            }
            "tab" | "down" => {
                self.move_active(1);
                KeyOutcome::Moved
            }
            "up" => {
                self.move_active(-1);
                KeyOutcome::Moved
            }
            "right" | "left" => {
                if self.cycle_choice(index, if key == "right" { 1 } else { -1 }) {
                    KeyOutcome::Edited
                } else {
                    KeyOutcome::Ignored
                }
            }
            "space" if self.fields[index].is_choice() => {
                self.cycle_choice(index, 1);
                KeyOutcome::Edited
            }
            _ => KeyOutcome::Ignored,
        }
    }
}

/// `(primary, alt)` to use when deciding whether a key press is a shortcut.
/// AltGr arrives on Windows as Ctrl+Alt and types characters such as `@`, `€`
/// or `\` on Spanish and other layouts; that combination with a printable
/// `key_char` that differs from the bare key is text, not a shortcut, so both
/// flags come back false. Real Ctrl/Alt shortcuts keep their flags.
pub fn typing_modifiers(
    key: &str,
    key_char: Option<&str>,
    control: bool,
    platform: bool,
    alt: bool,
) -> (bool, bool) {
    let altgr = control
        && alt
        && !platform
        && key_char.is_some_and(|text| {
            !text.is_empty()
                && !text.chars().any(char::is_control)
                && !text.eq_ignore_ascii_case(key)
        });
    if altgr {
        (false, false)
    } else {
        (control || platform, alt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> MiniForm {
        MiniForm::new(vec![
            MiniField::choice(
                "Field",
                "principal",
                vec!["principal".into(), "action".into()],
            ),
            MiniField::text("Pattern", ""),
        ])
    }

    fn press(form: &mut MiniForm, key: &str) -> KeyOutcome {
        form.handle_key(key, false, false, false, || None)
    }

    #[test]
    fn text_fields_leave_typing_and_deleting_to_the_text_input() {
        let mut f = form();
        f.set_active(1);
        for key in ["a", "space", "backspace", "left", "right", "home", "delete"] {
            assert_eq!(press(&mut f, key), KeyOutcome::Ignored, "{key}");
        }
        assert_eq!(f.value(1), "");
        assert!(f.fields[1].editor().insert("a b"));
        assert_eq!(f.value(1), "a b");
        assert_eq!(press(&mut f, "backspace"), KeyOutcome::Ignored);
        assert_eq!(f.value(1), "a b");
    }

    #[test]
    fn choices_cycle_and_ignore_typing() {
        let mut f = form();
        assert_eq!(press(&mut f, "right"), KeyOutcome::Edited);
        assert_eq!(f.value(0), "action");
        assert_eq!(press(&mut f, "space"), KeyOutcome::Edited);
        assert_eq!(f.value(0), "principal");
        assert_eq!(press(&mut f, "left"), KeyOutcome::Edited);
        assert_eq!(f.value(0), "action");
        assert_eq!(press(&mut f, "x"), KeyOutcome::Ignored);
        assert_eq!(press(&mut f, "backspace"), KeyOutcome::Ignored);
        assert_eq!(f.value(0), "action");
    }

    #[test]
    fn navigation_wraps_and_enter_escape_report_outcome() {
        let mut f = form();
        assert_eq!(press(&mut f, "tab"), KeyOutcome::Moved);
        assert_eq!(f.active, 1);
        assert_eq!(press(&mut f, "down"), KeyOutcome::Moved);
        assert_eq!(f.active, 0);
        assert_eq!(
            f.handle_key("tab", true, false, false, || None),
            KeyOutcome::Moved
        );
        assert_eq!(f.active, 1);
        assert_eq!(press(&mut f, "enter"), KeyOutcome::Submit);
        assert_eq!(press(&mut f, "escape"), KeyOutcome::Cancel);
    }

    #[test]
    fn paste_matches_choices_and_leaves_text_fields_to_the_text_input() {
        let mut f = form();
        assert_eq!(
            f.handle_key("v", false, true, false, || Some("ACTION\n".into())),
            KeyOutcome::Edited
        );
        assert_eq!(f.value(0), "action");
        assert_eq!(
            f.handle_key("v", false, true, false, || Some("nope".into())),
            KeyOutcome::Ignored
        );
        f.set_active(1);
        assert_eq!(
            f.handle_key("v", false, true, false, || Some("a*\nsecond".into())),
            KeyOutcome::Ignored
        );
        assert_eq!(f.value(1), "");
        assert_eq!(
            f.handle_key("c", false, true, false, || None),
            KeyOutcome::Ignored
        );
    }

    #[test]
    fn control_characters_are_not_inserted() {
        let mut f = form();
        f.set_active(1);
        assert!(!f.fields[1].editor().insert("\u{7}"));
        assert_eq!(f.value(1), "");
    }

    #[test]
    fn field_builders_set_the_edit_options() {
        let field = MiniField::text("Puerto", "").digits(5);
        assert!(field.opts.digits_only && field.opts.max_chars == Some(5));
        assert!(MiniField::text("P", "").secret().opts.secret);
        let pem = MiniField::text("CA", "").multiline();
        assert!(pem.opts.multiline && pem.opts.normalize_newlines);
    }

    #[test]
    fn set_value_moves_the_caret_to_the_end_and_drops_history() {
        let mut field = MiniField::text("A", "");
        field.editor().insert("viejo");
        field.edit.set(&field.value, 0, 0);
        field.set_value("nuevo valor");
        assert_eq!(field.editor().cursor(), "nuevo valor".len());
        assert!(field.editor().selection().is_empty());
    }

    #[test]
    fn choice_field_falls_back_to_first_choice() {
        let field = MiniField::choice("F", "nope", vec!["a".into(), "b".into()]);
        assert_eq!(field.value, "a");
    }

    #[test]
    fn typing_modifiers_let_altgr_characters_through() {
        // AltGr arrives as Ctrl+Alt with the produced character as key_char.
        for (key, ch) in [("2", "@"), ("e", "€"), ("º", "\\"), ("1", "|"), ("3", "#")] {
            assert_eq!(
                typing_modifiers(key, Some(ch), true, false, true),
                (false, false),
                "{ch}"
            );
        }
    }

    #[test]
    fn typing_modifiers_keep_real_shortcuts() {
        // Ctrl+V: no printable char different from the key.
        assert_eq!(
            typing_modifiers("v", Some("v"), true, false, false),
            (true, false)
        );
        assert_eq!(
            typing_modifiers("v", None, true, false, false),
            (true, false)
        );
        // Ctrl+Alt+x without a distinct character stays a shortcut.
        assert_eq!(
            typing_modifiers("x", Some("x"), true, false, true),
            (true, true)
        );
        // Alt+x alone is not text.
        assert_eq!(
            typing_modifiers("x", Some("x"), false, false, true),
            (false, true)
        );
        // Cmd+Alt never counts as AltGr.
        assert_eq!(
            typing_modifiers("2", Some("@"), false, true, true),
            (true, true)
        );
        // Control characters are never typed.
        assert_eq!(
            typing_modifiers("m", Some("\r"), true, false, true),
            (true, true)
        );
    }

    #[test]
    fn typing_modifiers_leave_plain_and_shifted_characters_alone() {
        assert_eq!(
            typing_modifiers("a", Some("a"), false, false, false),
            (false, false)
        );
        // Shift only changes key_char; it is not a Ctrl/Alt modifier.
        assert_eq!(
            typing_modifiers("2", Some("\""), false, false, false),
            (false, false)
        );
    }

    #[test]
    fn altgr_at_sign_is_text_for_the_field_and_not_a_shortcut() {
        let mut form = form();
        form.active = 1;
        let (primary, alt) = typing_modifiers("2", Some("@"), true, false, true);
        assert!(form.fields[1].editor().insert("@"));
        assert_eq!(form.fields[1].value, "@");
        // The key press itself triggers nothing in the form.
        assert_eq!(
            form.handle_key("2", false, primary, alt, || None),
            KeyOutcome::Ignored
        );
        assert_eq!(form.fields[1].value, "@");
    }
}
