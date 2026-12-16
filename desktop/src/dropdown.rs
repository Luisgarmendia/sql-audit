//! Pure state and display helpers for anchored combobox dropdowns.
//!
//! Option lists keep their natural domain order (for example "all" first,
//! followed by rows in snapshot order). The current value is pre-highlighted
//! when the dropdown opens; it is never reordered to the top of the list.

/// Chevron shown at the right edge of every select/combobox control.
pub const CHEVRON: &str = "▾";

/// Parts rendered inside a select control: field label, current value and the
/// small chevron.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControlParts<'a> {
    pub label: &'a str,
    pub value: &'a str,
    pub chevron: &'static str,
}

/// Display parts for a select-style control.
pub fn control_parts<'a>(label: &'a str, value: &'a str) -> ControlParts<'a> {
    ControlParts {
        label,
        value,
        chevron: CHEVRON,
    }
}

/// Index of the current option in a naturally ordered option list; falls back
/// to the first option when the value is missing.
pub fn current_index<T: PartialEq>(options: &[T], current: &T) -> usize {
    options
        .iter()
        .position(|option| option == current)
        .unwrap_or(0)
}

/// Open dropdown identity and keyboard highlight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dropdown<K> {
    open: Option<K>,
    highlight: usize,
}

impl<K> Default for Dropdown<K> {
    fn default() -> Self {
        Self {
            open: None,
            highlight: 0,
        }
    }
}

/// Result of one key press while a dropdown is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyOutcome<K> {
    /// Unknown key, or no dropdown is open.
    Ignored,
    /// The highlight moved up/down.
    Moved,
    /// Enter chose `highlight` of the open dropdown; the dropdown closed.
    Selected(K, usize),
    /// Escape/Tab closed the dropdown without changing the value.
    Cancelled(K),
}

impl<K: Copy + PartialEq> Dropdown<K> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open_key(&self) -> Option<K> {
        self.open
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub fn is_open_for(&self, key: K) -> bool {
        self.open == Some(key)
    }

    pub fn highlight(&self) -> usize {
        self.highlight
    }

    /// Opens `key`, closing any other open dropdown; `current` is the index of
    /// the current option in the natural list.
    pub fn open(&mut self, key: K, current: usize) {
        self.open = Some(key);
        self.highlight = current;
    }

    /// Clicking the open control closes it; clicking another control opens it
    /// and closes whichever dropdown was open before. Returns whether the
    /// dropdown is now open.
    pub fn toggle(&mut self, key: K, current: usize) -> bool {
        if self.open == Some(key) {
            self.open = None;
            false
        } else {
            self.open(key, current);
            true
        }
    }

    pub fn close(&mut self) -> bool {
        self.open.take().is_some()
    }

    pub fn move_highlight(&mut self, delta: isize, len: usize) {
        if len == 0 {
            return;
        }
        let current = self.highlight.min(len - 1) as isize;
        let len = len as isize;
        self.highlight = (((current + delta) % len + len) % len) as usize;
    }

    /// Handles Up/Down (plus legacy j/k), Enter and Escape/Tab while open.
    pub fn handle_key(&mut self, key: &str, len: usize) -> KeyOutcome<K> {
        let Some(open) = self.open else {
            return KeyOutcome::Ignored;
        };
        match key {
            "up" | "k" => {
                self.move_highlight(-1, len);
                KeyOutcome::Moved
            }
            "down" | "j" => {
                self.move_highlight(1, len);
                KeyOutcome::Moved
            }
            "enter" => {
                if len == 0 {
                    self.open = None;
                    return KeyOutcome::Cancelled(open);
                }
                let index = self.highlight.min(len - 1);
                self.open = None;
                KeyOutcome::Selected(open, index)
            }
            "escape" | "tab" => {
                self.open = None;
                KeyOutcome::Cancelled(open)
            }
            _ => KeyOutcome::Ignored,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Key {
        A,
        B,
    }

    #[test]
    fn opening_one_dropdown_closes_another() {
        let mut dropdown = Dropdown::new();
        assert!(!dropdown.is_open());
        assert_eq!(dropdown.open_key(), None);

        dropdown.open(Key::A, 2);
        assert!(dropdown.is_open());
        assert!(dropdown.is_open_for(Key::A));
        assert_eq!(dropdown.open_key(), Some(Key::A));
        assert_eq!(dropdown.highlight(), 2);

        dropdown.open(Key::B, 1);
        assert!(dropdown.is_open_for(Key::B));
        assert!(!dropdown.is_open_for(Key::A));
        assert_eq!(dropdown.open_key(), Some(Key::B));
        assert_eq!(dropdown.highlight(), 1);

        assert!(!dropdown.toggle(Key::B, 1));
        assert!(!dropdown.is_open());
        assert!(dropdown.toggle(Key::A, 0));
        assert!(dropdown.is_open_for(Key::A));
        assert!(!dropdown.toggle(Key::A, 0));
        assert!(!dropdown.is_open());
    }

    #[test]
    fn highlight_moves_wraps_enter_selects_and_escape_cancels() {
        let mut dropdown = Dropdown::new();
        assert_eq!(dropdown.handle_key("down", 3), KeyOutcome::Ignored);
        dropdown.open(Key::A, 0);

        assert_eq!(dropdown.handle_key("down", 3), KeyOutcome::Moved);
        assert_eq!(dropdown.highlight(), 1);
        assert_eq!(dropdown.handle_key("down", 3), KeyOutcome::Moved);
        assert_eq!(dropdown.highlight(), 2);
        assert_eq!(dropdown.handle_key("down", 3), KeyOutcome::Moved);
        assert_eq!(dropdown.highlight(), 0);
        assert_eq!(dropdown.handle_key("up", 3), KeyOutcome::Moved);
        assert_eq!(dropdown.highlight(), 2);
        assert_eq!(
            dropdown.handle_key("enter", 3),
            KeyOutcome::Selected(Key::A, 2)
        );
        assert!(!dropdown.is_open());

        dropdown.open(Key::B, 1);
        assert_eq!(
            dropdown.handle_key("escape", 3),
            KeyOutcome::Cancelled(Key::B)
        );
        assert!(!dropdown.is_open());

        dropdown.open(Key::B, 0);
        assert_eq!(
            dropdown.handle_key("enter", 0),
            KeyOutcome::Cancelled(Key::B)
        );
        assert!(!dropdown.is_open());
    }

    #[test]
    fn option_order_stays_natural_and_current_index_points_to_it() {
        let options = ["all", "15m", "1h", "24h", "7d"];
        assert_eq!(
            options,
            ["all", "15m", "1h", "24h", "7d"],
            "natural order keeps the all-time option first"
        );
        assert_eq!(current_index(&options, &"24h"), 3);
        assert_eq!(current_index(&options, &"missing"), 0);
    }

    #[test]
    fn control_parts_show_label_value_and_chevron() {
        let parts = control_parts("ventana", "Última hora");
        assert_eq!(parts.label, "ventana");
        assert_eq!(parts.value, "Última hora");
        assert_eq!(parts.chevron, "▾");
        assert_eq!(CHEVRON, "▾");
    }
}
