//! Keyboard-driven single-line input forms shared by the Noise rule form and
//! the SQL script option form. Pure state: no GPUI types, so it is unit tested.

/// One editable line: free text, or a choice cycled with ←/→/Space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MiniField {
    pub label: String,
    pub value: String,
    pub hint: String,
    pub choices: Vec<String>,
}

impl MiniField {
    pub fn text(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            hint: String::new(),
            choices: Vec::new(),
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
        }
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }

    pub fn is_choice(&self) -> bool {
        !self.choices.is_empty()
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

    pub fn move_active(&mut self, delta: isize) {
        let len = self.fields.len() as isize;
        if len > 0 {
            self.active = (((self.active as isize + delta) % len + len) % len) as usize;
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

    /// Handles one key press. `paste` is only consulted for Ctrl/Cmd+V.
    pub fn handle_key(
        &mut self,
        key: &str,
        key_char: Option<&str>,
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
            let Some(text) = paste() else {
                return KeyOutcome::Ignored;
            };
            let line = text.lines().next().unwrap_or("").trim_end().to_string();
            let field = &mut self.fields[index];
            if field.is_choice() {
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
            field.value.push_str(&line);
            return KeyOutcome::Edited;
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
            "backspace" => {
                let field = &mut self.fields[index];
                if field.is_choice() || field.value.pop().is_none() {
                    KeyOutcome::Ignored
                } else {
                    KeyOutcome::Edited
                }
            }
            "space" => {
                if self.fields[index].is_choice() {
                    self.cycle_choice(index, 1);
                } else {
                    self.fields[index].value.push(' ');
                }
                KeyOutcome::Edited
            }
            _ => match key_char {
                Some(text) if !text.is_empty() && !text.chars().any(char::is_control) => {
                    if self.fields[index].is_choice() {
                        KeyOutcome::Ignored
                    } else {
                        self.fields[index].value.push_str(text);
                        KeyOutcome::Edited
                    }
                }
                _ => KeyOutcome::Ignored,
            },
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

    fn press(form: &mut MiniForm, key: &str, ch: Option<&str>) -> KeyOutcome {
        form.handle_key(key, ch, false, false, false, || None)
    }

    #[test]
    fn text_typing_backspace_and_space() {
        let mut f = form();
        f.set_active(1);
        assert_eq!(press(&mut f, "a", Some("a")), KeyOutcome::Edited);
        assert_eq!(press(&mut f, "space", None), KeyOutcome::Edited);
        assert_eq!(press(&mut f, "b", Some("b")), KeyOutcome::Edited);
        assert_eq!(f.value(1), "a b");
        assert_eq!(press(&mut f, "backspace", None), KeyOutcome::Edited);
        assert_eq!(f.value(1), "a ");
        f.fields[1].value.clear();
        assert_eq!(press(&mut f, "backspace", None), KeyOutcome::Ignored);
    }

    #[test]
    fn choices_cycle_and_ignore_typing() {
        let mut f = form();
        assert_eq!(press(&mut f, "right", None), KeyOutcome::Edited);
        assert_eq!(f.value(0), "action");
        assert_eq!(press(&mut f, "space", None), KeyOutcome::Edited);
        assert_eq!(f.value(0), "principal");
        assert_eq!(press(&mut f, "left", None), KeyOutcome::Edited);
        assert_eq!(f.value(0), "action");
        assert_eq!(press(&mut f, "x", Some("x")), KeyOutcome::Ignored);
        assert_eq!(press(&mut f, "backspace", None), KeyOutcome::Ignored);
        assert_eq!(f.value(0), "action");
    }

    #[test]
    fn navigation_wraps_and_enter_escape_report_outcome() {
        let mut f = form();
        assert_eq!(press(&mut f, "tab", None), KeyOutcome::Moved);
        assert_eq!(f.active, 1);
        assert_eq!(press(&mut f, "down", None), KeyOutcome::Moved);
        assert_eq!(f.active, 0);
        assert_eq!(
            f.handle_key("tab", None, true, false, false, || None),
            KeyOutcome::Moved
        );
        assert_eq!(f.active, 1);
        assert_eq!(press(&mut f, "enter", None), KeyOutcome::Submit);
        assert_eq!(press(&mut f, "escape", None), KeyOutcome::Cancel);
    }

    #[test]
    fn paste_appends_first_line_and_matches_choices() {
        let mut f = form();
        assert_eq!(
            f.handle_key("v", None, false, true, false, || Some("ACTION\n".into())),
            KeyOutcome::Edited
        );
        assert_eq!(f.value(0), "action");
        f.set_active(1);
        assert_eq!(
            f.handle_key("v", None, false, true, false, || Some("a*\nsecond".into())),
            KeyOutcome::Edited
        );
        assert_eq!(f.value(1), "a*");
        assert_eq!(
            f.handle_key("c", None, false, true, false, || None),
            KeyOutcome::Ignored
        );
    }

    #[test]
    fn control_characters_are_not_inserted() {
        let mut f = form();
        f.set_active(1);
        assert_eq!(press(&mut f, "x", Some("\u{7}")), KeyOutcome::Ignored);
        assert_eq!(f.value(1), "");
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
    fn altgr_at_sign_reaches_the_mini_form_field() {
        let mut form = form();
        form.active = 1;
        let (primary, alt) = typing_modifiers("2", Some("@"), true, false, true);
        let outcome = form.handle_key("2", Some("@"), false, primary, alt, || None);
        assert_eq!(outcome, KeyOutcome::Edited);
        assert_eq!(form.fields[1].value, "@");
        // The same key press read as a raw Ctrl+Alt shortcut is ignored.
        assert_eq!(
            form.handle_key("2", Some("@"), false, true, true, || None),
            KeyOutcome::Ignored
        );
        assert_eq!(form.fields[1].value, "@");
    }
}
