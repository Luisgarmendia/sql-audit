//! Editing model shared by every text field of the desktop console. Pure
//! state (no GPUI types): a value `String`, an [`EditState`] with the caret,
//! selection, IME mark, undo history and scroll, and [`Editor`], which applies
//! editing commands to both. Offsets are UTF-8 byte offsets and always land on
//! `char` boundaries.

use std::ops::Range;

/// Offset meaning "after the last character" for a freshly created state.
const END: usize = usize::MAX;
const UNDO_LIMIT: usize = 100;
/// Glyph shown for each character of a secret value.
pub const MASK: char = '•';

/// Per-field behaviour switches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EditOpts {
    /// Enter inserts a line break and Up/Down move between lines.
    pub multiline: bool,
    /// Rendered masked; copy and cut are disabled and no history is kept.
    pub secret: bool,
    /// Only ASCII digits are accepted.
    pub digits_only: bool,
    /// Maximum number of characters accepted.
    pub max_chars: Option<usize>,
    /// `\r\n` and `\r` become `\n` on the way in (multi-line fields).
    pub normalize_newlines: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Typing,
    DeleteBack,
    DeleteForward,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    text: String,
    cursor: usize,
    anchor: usize,
}

/// Caret, selection and history of one field. The value itself lives next to
/// it (the owner keeps `value: String` public), so every offset is clamped
/// against the current text before use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditState {
    cursor: usize,
    anchor: usize,
    /// IME composition in progress.
    pub marked: Option<Range<usize>>,
    /// Horizontal scroll in whole pixels.
    pub scroll_x: i32,
    /// First visible line of a multi-line field.
    pub scroll_line: i32,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last: Option<Kind>,
}

impl Default for EditState {
    fn default() -> Self {
        Self {
            cursor: END,
            anchor: END,
            marked: None,
            scroll_x: 0,
            scroll_line: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            last: None,
        }
    }
}

fn clamp(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

impl EditState {
    /// Caret after the last character, nothing selected, history dropped.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn cursor(&self, text: &str) -> usize {
        clamp(text, self.cursor)
    }

    pub fn anchor(&self, text: &str) -> usize {
        clamp(text, self.anchor)
    }

    /// Selected byte range (empty when only a caret).
    pub fn range(&self, text: &str) -> Range<usize> {
        let (a, c) = (self.anchor(text), self.cursor(text));
        a.min(c)..a.max(c)
    }

    #[cfg(test)]
    pub fn has_selection(&self, text: &str) -> bool {
        self.cursor(text) != self.anchor(text)
    }

    /// Selection with the direction kept: `(anchor, cursor)`.
    pub fn set(&mut self, text: &str, anchor: usize, cursor: usize) {
        self.anchor = clamp(text, anchor);
        self.cursor = clamp(text, cursor);
        self.last = None;
    }

    fn snapshot(&self, text: &str) -> Snapshot {
        Snapshot {
            text: text.to_string(),
            cursor: self.cursor(text),
            anchor: self.anchor(text),
        }
    }
}

// ---- character classes and navigation --------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Punct,
}

fn class(ch: char) -> Class {
    if ch.is_whitespace() {
        Class::Space
    } else if ch.is_alphanumeric() || ch == '_' {
        Class::Word
    } else {
        Class::Punct
    }
}

pub fn prev_char(text: &str, offset: usize) -> usize {
    let offset = clamp(text, offset);
    text[..offset]
        .char_indices()
        .next_back()
        .map(|(index, _)| index)
        .unwrap_or(0)
}

pub fn next_char(text: &str, offset: usize) -> usize {
    let offset = clamp(text, offset);
    text[offset..]
        .chars()
        .next()
        .map(|ch| offset + ch.len_utf8())
        .unwrap_or(text.len())
}

/// Start of the word before `offset` (Ctrl+Left): blanks are skipped, then a
/// run of letters/digits or a run of symbols. `DOMINIO\usuario` therefore has
/// three stops: `DOMINIO`, `\` and `usuario`.
pub fn prev_word(text: &str, offset: usize) -> usize {
    let mut index = clamp(text, offset);
    while index > 0 {
        let before = prev_char(text, index);
        if class(text[before..index].chars().next().unwrap_or(' ')) != Class::Space {
            break;
        }
        index = before;
    }
    let Some(first) = text[..index].chars().next_back() else {
        return 0;
    };
    let wanted = class(first);
    while index > 0 {
        let before = prev_char(text, index);
        if class(text[before..index].chars().next().unwrap_or(' ')) != wanted {
            break;
        }
        index = before;
    }
    index
}

/// Start of the next word after `offset` (Ctrl+Right).
pub fn next_word(text: &str, offset: usize) -> usize {
    let mut index = clamp(text, offset);
    if let Some(first) = text[index..].chars().next() {
        let wanted = class(first);
        if wanted != Class::Space {
            while let Some(ch) = text[index..].chars().next() {
                if class(ch) != wanted {
                    break;
                }
                index += ch.len_utf8();
            }
        }
    }
    while let Some(ch) = text[index..].chars().next() {
        if class(ch) != Class::Space {
            break;
        }
        index += ch.len_utf8();
    }
    index
}

/// Run of same-class characters around `offset` (double click).
pub fn word_range(text: &str, offset: usize) -> Range<usize> {
    let offset = clamp(text, offset);
    let Some(at) = text[offset..]
        .chars()
        .next()
        .or_else(|| text[..offset].chars().next_back())
    else {
        return offset..offset;
    };
    let wanted = class(at);
    let mut start = if text[offset..].chars().next().is_some() {
        offset
    } else {
        prev_char(text, offset)
    };
    let mut end = start;
    while start > 0 {
        let before = prev_char(text, start);
        if class(text[before..start].chars().next().unwrap_or(' ')) != wanted {
            break;
        }
        start = before;
    }
    while let Some(ch) = text[end..].chars().next() {
        if class(ch) != wanted {
            break;
        }
        end += ch.len_utf8();
    }
    start..end
}

pub fn line_start(text: &str, offset: usize) -> usize {
    let offset = clamp(text, offset);
    text[..offset].rfind('\n').map(|i| i + 1).unwrap_or(0)
}

pub fn line_end(text: &str, offset: usize) -> usize {
    let offset = clamp(text, offset);
    text[offset..]
        .find('\n')
        .map(|i| offset + i)
        .unwrap_or(text.len())
}

/// Same column one line up (`up`) or down; the first/last line goes to the
/// start/end of the text.
fn vertical(text: &str, offset: usize, up: bool) -> usize {
    let offset = clamp(text, offset);
    let start = line_start(text, offset);
    let column = text[start..offset].chars().count();
    let target_start = if up {
        if start == 0 {
            return 0;
        }
        line_start(text, start - 1)
    } else {
        let end = line_end(text, offset);
        if end >= text.len() {
            return text.len();
        }
        end + 1
    };
    let target_end = line_end(text, target_start);
    let mut index = target_start;
    for _ in 0..column {
        if index >= target_end {
            break;
        }
        index = next_char(text, index);
    }
    index.min(target_end)
}

// ---- UTF-16 (platform text input) and masking -------------------------------

pub fn utf16_from_utf8(text: &str, offset: usize) -> usize {
    text[..clamp(text, offset)].encode_utf16().count()
}

pub fn utf8_from_utf16(text: &str, offset: usize) -> usize {
    let mut utf16 = 0;
    for (index, ch) in text.char_indices() {
        if utf16 >= offset {
            return index;
        }
        utf16 += ch.len_utf16();
    }
    text.len()
}

pub fn range_to_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    utf16_from_utf8(text, range.start)..utf16_from_utf8(text, range.end)
}

pub fn range_from_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    utf8_from_utf16(text, range.start)..utf8_from_utf16(text, range.end)
}

/// What a secret value looks like on screen.
pub fn masked(text: &str) -> String {
    text.chars().map(|_| MASK).collect()
}

/// Offset in the masked rendering of the original offset `offset`.
pub fn mask_offset(text: &str, offset: usize) -> usize {
    text[..clamp(text, offset)].chars().count() * MASK.len_utf8()
}

/// Original offset for an offset in the masked rendering.
pub fn unmask_offset(text: &str, shown: usize) -> usize {
    text.char_indices()
        .nth(shown / MASK.len_utf8())
        .map(|(index, _)| index)
        .unwrap_or(text.len())
}

/// New scroll so that `pos` (caret) stays inside a viewport of `size` over
/// content of `content` units, keeping `margin` units of context.
pub fn reveal(scroll: i32, pos: i32, size: i32, content: i32, margin: i32) -> i32 {
    let max = (content + margin - size).max(0);
    let mut scroll = scroll.clamp(0, max);
    if pos < scroll {
        scroll = pos;
    } else if pos + margin > scroll + size {
        scroll = pos + margin - size;
    }
    scroll.clamp(0, max)
}

// ---- commands ---------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    Home,
    End,
    DocStart,
    DocEnd,
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmd {
    Move { motion: Motion, extend: bool },
    SelectAll,
    Backspace,
    Delete,
    BackspaceWord,
    DeleteWord,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
}

/// Command a key press stands for in a text field. `ctrl` is Ctrl (or Cmd).
pub fn command_for_key(key: &str, shift: bool, ctrl: bool, multiline: bool) -> Option<Cmd> {
    let mv = |motion| {
        Some(Cmd::Move {
            motion,
            extend: shift,
        })
    };
    match key {
        "left" => mv(if ctrl { Motion::WordLeft } else { Motion::Left }),
        "right" => mv(if ctrl {
            Motion::WordRight
        } else {
            Motion::Right
        }),
        "home" => mv(if ctrl { Motion::DocStart } else { Motion::Home }),
        "end" => mv(if ctrl { Motion::DocEnd } else { Motion::End }),
        "up" if multiline && !ctrl => mv(Motion::Up),
        "down" if multiline && !ctrl => mv(Motion::Down),
        "backspace" => Some(if ctrl {
            Cmd::BackspaceWord
        } else {
            Cmd::Backspace
        }),
        "delete" => Some(if ctrl { Cmd::DeleteWord } else { Cmd::Delete }),
        _ if ctrl => match key.to_ascii_lowercase().as_str() {
            "a" => Some(Cmd::SelectAll),
            "c" => Some(Cmd::Copy),
            "x" => Some(Cmd::Cut),
            "v" => Some(Cmd::Paste),
            "z" if shift => Some(Cmd::Redo),
            "z" => Some(Cmd::Undo),
            "y" => Some(Cmd::Redo),
            _ => None,
        },
        _ => None,
    }
}

/// Result of [`Editor::run`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// The key was a text-editing key for this field and must not reach
    /// anything else.
    pub handled: bool,
    /// The text changed.
    pub changed: bool,
    /// Text for the system clipboard (copy and cut).
    pub clipboard: Option<String>,
}

impl Outcome {
    fn moved() -> Self {
        Self {
            handled: true,
            ..Self::default()
        }
    }
}

/// Applies edits to a value and its [`EditState`].
pub struct Editor<'a> {
    pub text: &'a mut String,
    pub state: &'a mut EditState,
    pub opts: EditOpts,
}

impl<'a> Editor<'a> {
    pub fn new(text: &'a mut String, state: &'a mut EditState, opts: EditOpts) -> Self {
        Self { text, state, opts }
    }

    pub fn cursor(&self) -> usize {
        self.state.cursor(self.text)
    }

    pub fn selection(&self) -> Range<usize> {
        self.state.range(self.text)
    }

    fn checkpoint(&mut self, kind: Option<Kind>) {
        if self.opts.secret {
            return;
        }
        if kind.is_some() && self.state.last == kind {
            return;
        }
        let snapshot = self.state.snapshot(self.text);
        self.state.undo.push(snapshot);
        if self.state.undo.len() > UNDO_LIMIT {
            self.state.undo.remove(0);
        }
        self.state.redo.clear();
        self.state.last = kind;
    }

    fn put_cursor(&mut self, cursor: usize, extend: bool) {
        let cursor = clamp(self.text, cursor);
        if !extend {
            self.state.anchor = cursor;
        }
        self.state.cursor = cursor;
        self.state.last = None;
    }

    /// Replaces `range` with `new` (no filtering): caret after the new text,
    /// IME mark cleared.
    fn splice(&mut self, range: Range<usize>, new: &str) {
        let start = clamp(self.text, range.start);
        let end = clamp(self.text, range.end).max(start);
        self.text.replace_range(start..end, new);
        self.state.cursor = start + new.len();
        self.state.anchor = self.state.cursor;
        self.state.marked = None;
    }

    /// What of `input` this field accepts, given that `replacing` is about to
    /// be overwritten. `None` when nothing acceptable is left.
    fn accept(&self, input: &str, replacing: &Range<usize>) -> Option<String> {
        let normalized;
        let input = if self.opts.normalize_newlines {
            normalized = input.replace("\r\n", "\n").replace('\r', "\n");
            normalized.as_str()
        } else {
            input
        };
        let mut kept: String = input
            .chars()
            .filter(|&ch| {
                if self.opts.digits_only {
                    ch.is_ascii_digit()
                } else if self.opts.multiline && ch == '\n' {
                    true
                } else {
                    !ch.is_control()
                }
            })
            .collect();
        if let Some(max) = self.opts.max_chars {
            let others = self.text.chars().count() - self.text[replacing.clone()].chars().count();
            let room = max.saturating_sub(others);
            kept = kept.chars().take(room).collect();
        }
        if kept.is_empty() && !input.is_empty() {
            None
        } else {
            Some(kept)
        }
    }

    /// Typed or composed text from the platform: replaces `range` (default:
    /// the IME mark, else the selection). Returns whether the text changed.
    pub fn replace(&mut self, range: Option<Range<usize>>, input: &str) -> bool {
        let range = range
            .map(|r| clamp(self.text, r.start)..clamp(self.text, r.end))
            .or_else(|| self.state.marked.clone())
            .map(|r| clamp(self.text, r.start)..clamp(self.text, r.end.max(r.start)))
            .unwrap_or_else(|| self.selection());
        let Some(kept) = self.accept(input, &range) else {
            return false;
        };
        if kept.is_empty() && range.is_empty() {
            self.state.marked = None;
            return false;
        }
        let kind = (range.is_empty() && self.state.marked.is_none()).then_some(Kind::Typing);
        self.checkpoint(kind);
        self.splice(range, &kept);
        true
    }

    /// Inserts `input` over the selection.
    pub fn insert(&mut self, input: &str) -> bool {
        let selection = self.selection();
        self.replace(Some(selection), input)
    }

    /// IME composition: replaces `range` with `input` and marks it.
    /// `selected` is relative to the inserted text.
    pub fn replace_and_mark(
        &mut self,
        range: Option<Range<usize>>,
        input: &str,
        selected: Option<Range<usize>>,
    ) -> bool {
        let range = range
            .map(|r| clamp(self.text, r.start)..clamp(self.text, r.end))
            .or_else(|| self.state.marked.clone())
            .map(|r| clamp(self.text, r.start)..clamp(self.text, r.end.max(r.start)))
            .unwrap_or_else(|| self.selection());
        let Some(kept) = self.accept(input, &range) else {
            return false;
        };
        self.checkpoint(None);
        let start = range.start;
        self.splice(range, &kept);
        if !kept.is_empty() {
            self.state.marked = Some(start..start + kept.len());
        }
        if let Some(selected) = selected {
            let a = clamp(&kept, selected.start);
            let b = clamp(&kept, selected.end);
            self.state.anchor = start + a;
            self.state.cursor = start + b;
        }
        true
    }

    /// Mouse press: caret, word (double click) or everything (triple click).
    pub fn click(&mut self, offset: usize, count: usize, extend: bool) {
        let offset = clamp(self.text, offset);
        match count {
            0 | 1 => self.put_cursor(offset, extend),
            2 => {
                let word = word_range(self.text, offset);
                self.state.anchor = word.start;
                self.state.cursor = word.end;
                self.state.last = None;
            }
            _ => self.select_all(),
        }
    }

    /// Mouse drag: extends the selection to `offset`.
    pub fn drag_to(&mut self, offset: usize) {
        self.put_cursor(offset, true);
    }

    pub fn select_all(&mut self) {
        self.state.anchor = 0;
        self.state.cursor = self.text.len();
        self.state.last = None;
    }

    fn moved_to(&self, motion: Motion) -> usize {
        let at = self.cursor();
        let text: &str = self.text;
        match motion {
            Motion::Left => prev_char(text, at),
            Motion::Right => next_char(text, at),
            Motion::WordLeft => prev_word(text, at),
            Motion::WordRight => next_word(text, at),
            Motion::Home if self.opts.multiline => line_start(text, at),
            Motion::End if self.opts.multiline => line_end(text, at),
            Motion::Home | Motion::DocStart => 0,
            Motion::End | Motion::DocEnd => text.len(),
            Motion::Up => vertical(text, at, true),
            Motion::Down => vertical(text, at, false),
        }
    }

    fn delete(&mut self, motion: Motion, kind: Kind) -> Outcome {
        let mut range = self.selection();
        let had_selection = !range.is_empty();
        if range.is_empty() {
            let target = self.moved_to(motion);
            range = target.min(range.start)..target.max(range.end);
        }
        if range.is_empty() {
            return Outcome {
                handled: true,
                ..Outcome::default()
            };
        }
        let coalesce =
            (!had_selection && matches!(motion, Motion::Left | Motion::Right)).then_some(kind);
        self.checkpoint(coalesce);
        self.splice(range, "");
        Outcome {
            handled: true,
            changed: true,
            clipboard: None,
        }
    }

    fn restore(&mut self, snapshot: Snapshot) {
        *self.text = snapshot.text;
        self.state.cursor = snapshot.cursor;
        self.state.anchor = snapshot.anchor;
        self.state.marked = None;
        self.state.last = None;
    }

    /// Applies one command. `paste` supplies the clipboard text on demand.
    pub fn run(&mut self, cmd: Cmd, paste: impl FnOnce() -> Option<String>) -> Outcome {
        match cmd {
            Cmd::Move { motion, extend } => {
                let selection = self.selection();
                let target = match (motion, extend, selection.is_empty()) {
                    (Motion::Left, false, false) => selection.start,
                    (Motion::Right, false, false) => selection.end,
                    _ => self.moved_to(motion),
                };
                self.put_cursor(target, extend);
                Outcome::moved()
            }
            Cmd::SelectAll => {
                self.select_all();
                Outcome::moved()
            }
            Cmd::Backspace => self.delete(Motion::Left, Kind::DeleteBack),
            Cmd::Delete => self.delete(Motion::Right, Kind::DeleteForward),
            Cmd::BackspaceWord => self.delete(Motion::WordLeft, Kind::DeleteBack),
            Cmd::DeleteWord => self.delete(Motion::WordRight, Kind::DeleteForward),
            Cmd::Copy | Cmd::Cut => {
                if self.opts.secret {
                    // Secrets never reach the clipboard.
                    return Outcome::moved();
                }
                let selection = self.selection();
                if selection.is_empty() {
                    return Outcome::default();
                }
                let clipboard = Some(self.text[selection.clone()].to_string());
                if cmd == Cmd::Cut {
                    self.checkpoint(None);
                    self.splice(selection, "");
                    return Outcome {
                        handled: true,
                        changed: true,
                        clipboard,
                    };
                }
                Outcome {
                    handled: true,
                    changed: false,
                    clipboard,
                }
            }
            Cmd::Paste => {
                let Some(clip) = paste() else {
                    return Outcome::moved();
                };
                let clip = if self.opts.multiline {
                    clip
                } else {
                    clip.lines().next().unwrap_or("").trim_end().to_string()
                };
                let changed = self.insert_checkpointed(&clip);
                Outcome {
                    handled: true,
                    changed,
                    clipboard: None,
                }
            }
            Cmd::Undo | Cmd::Redo => {
                if self.opts.secret {
                    return Outcome::moved();
                }
                let source = if cmd == Cmd::Undo {
                    self.state.undo.pop()
                } else {
                    self.state.redo.pop()
                };
                let Some(snapshot) = source else {
                    return Outcome::moved();
                };
                let current = self.state.snapshot(self.text);
                if cmd == Cmd::Undo {
                    self.state.redo.push(current);
                } else {
                    self.state.undo.push(current);
                }
                self.restore(snapshot);
                Outcome {
                    handled: true,
                    changed: true,
                    clipboard: None,
                }
            }
        }
    }

    /// Paste is its own undo step, never merged with typing.
    fn insert_checkpointed(&mut self, input: &str) -> bool {
        self.state.last = None;
        let selection = self.selection();
        let Some(kept) = self.accept(input, &selection) else {
            return false;
        };
        if kept.is_empty() && selection.is_empty() {
            return false;
        }
        self.checkpoint(None);
        self.splice(selection, &kept);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor<'a>(text: &'a mut String, state: &'a mut EditState) -> Editor<'a> {
        Editor::new(text, state, EditOpts::default())
    }

    fn run(text: &mut String, state: &mut EditState, opts: EditOpts, cmd: Cmd) -> Outcome {
        Editor::new(text, state, opts).run(cmd, || None)
    }

    fn mv(motion: Motion, extend: bool) -> Cmd {
        Cmd::Move { motion, extend }
    }

    fn with(text: &str, anchor: usize, cursor: usize) -> (String, EditState) {
        let mut state = EditState::default();
        state.set(text, anchor, cursor);
        (text.to_string(), state)
    }

    #[test]
    fn a_new_state_puts_the_caret_at_the_end() {
        let text = "hola".to_string();
        let state = EditState::default();
        assert_eq!((state.cursor(&text), state.anchor(&text)), (4, 4));
    }

    #[test]
    fn typing_inserts_at_the_caret_and_replaces_the_selection() {
        let (mut t, mut s) = with("abcd", 2, 2);
        assert!(editor(&mut t, &mut s).insert("XY"));
        assert_eq!((t.as_str(), s.cursor(&t)), ("abXYcd", 4));
        s.set(&t, 1, 5);
        assert!(editor(&mut t, &mut s).insert("-"));
        assert_eq!((t.as_str(), s.cursor(&t), s.anchor(&t)), ("a-d", 2, 2));
    }

    #[test]
    fn control_characters_are_never_inserted_and_keep_the_selection() {
        let (mut t, mut s) = with("abc", 0, 3);
        assert!(!editor(&mut t, &mut s).insert("\u{8}"));
        assert!(!editor(&mut t, &mut s).insert("\n"));
        assert_eq!(t, "abc");
        assert!(s.has_selection(&t));
    }

    #[test]
    fn digits_only_and_max_chars_filter_typed_and_pasted_text() {
        let opts = EditOpts {
            digits_only: true,
            max_chars: Some(5),
            ..EditOpts::default()
        };
        let (mut t, mut s) = with("12", 2, 2);
        let mut e = Editor::new(&mut t, &mut s, opts);
        assert!(!e.insert("x"));
        assert!(e.insert("3a4b5678"));
        assert_eq!(t, "12345");
        let (mut t, mut s) = with("12345", 1, 3);
        assert!(Editor::new(&mut t, &mut s, opts).insert("987"));
        assert_eq!(t, "19845");
    }

    #[test]
    fn utf8_boundaries_hold_for_accents_enye_and_emoji() {
        let (mut t, mut s) = with("añé😀z", 0, 0);
        let opts = EditOpts::default();
        for expected in [1, 3, 5, 9, 10] {
            run(&mut t, &mut s, opts, mv(Motion::Right, false));
            assert_eq!(s.cursor(&t), expected);
        }
        for expected in [9, 5, 3, 1, 0] {
            run(&mut t, &mut s, opts, mv(Motion::Left, false));
            assert_eq!(s.cursor(&t), expected);
        }
        s.set(&t, 6, 6);
        assert_eq!(s.cursor(&t), 5, "an offset inside the emoji clamps back");
        s.set(&t, 9, 9);
        run(&mut t, &mut s, opts, Cmd::Backspace);
        assert_eq!(t, "añéz");
        run(&mut t, &mut s, opts, Cmd::Backspace);
        assert_eq!(t, "añz");
        run(&mut t, &mut s, opts, Cmd::Backspace);
        assert_eq!(t, "az");
    }

    #[test]
    fn delete_removes_the_character_after_the_caret() {
        let (mut t, mut s) = with("ñandú", 0, 0);
        let opts = EditOpts::default();
        let out = run(&mut t, &mut s, opts, Cmd::Delete);
        assert!(out.changed && out.handled);
        assert_eq!(t, "andú");
        s.set(&t, t.len(), t.len());
        run(&mut t, &mut s, opts, Cmd::Delete);
        assert_eq!(t, "andú", "Delete at the end changes nothing");
        run(&mut t, &mut s, opts, Cmd::Delete);
        assert_eq!(t, "andú");
    }

    #[test]
    fn backspace_and_delete_over_a_selection_remove_just_the_selection() {
        let opts = EditOpts::default();
        let (mut t, mut s) = with("abcdef", 4, 1);
        run(&mut t, &mut s, opts, Cmd::Backspace);
        assert_eq!((t.as_str(), s.cursor(&t)), ("aef", 1));
        let (mut t, mut s) = with("abcdef", 1, 4);
        run(&mut t, &mut s, opts, Cmd::Delete);
        assert_eq!((t.as_str(), s.cursor(&t)), ("aef", 1));
    }

    #[test]
    fn word_jumps_stop_at_accented_words_paths_and_emails() {
        let t = "canción de ñandú";
        assert_eq!(next_word(t, 0), "canción ".len());
        assert_eq!(next_word(t, "canción ".len()), "canción de ".len());
        assert_eq!(prev_word(t, t.len()), "canción de ".len());
        assert_eq!(prev_word(t, "canción de ".len()), "canción ".len());
        assert_eq!(prev_word(t, 3), 0);

        let login = "DOMINIO\\usuario";
        assert_eq!(prev_word(login, login.len()), "DOMINIO\\".len());
        assert_eq!(prev_word(login, "DOMINIO\\".len()), "DOMINIO".len());
        assert_eq!(prev_word(login, "DOMINIO".len()), 0);
        assert_eq!(next_word(login, 0), "DOMINIO".len());
        assert_eq!(next_word(login, "DOMINIO".len()), "DOMINIO\\".len());
        assert_eq!(next_word(login, "DOMINIO\\".len()), login.len());

        let mail = "ana.perez@contoso.edu";
        let stops: Vec<usize> = std::iter::successors(Some(0), |&at| {
            let next = next_word(mail, at);
            (next > at).then_some(next)
        })
        .collect();
        assert_eq!(
            stops,
            [0, 3, 4, 9, 10, mail.len() - 4, mail.len() - 3, mail.len()]
        );
    }

    #[test]
    fn ctrl_backspace_and_ctrl_delete_remove_one_word() {
        let opts = EditOpts::default();
        let (mut t, mut s) = with("uno dos tres", 12, 12);
        run(&mut t, &mut s, opts, Cmd::BackspaceWord);
        assert_eq!(t, "uno dos ");
        run(&mut t, &mut s, opts, Cmd::BackspaceWord);
        assert_eq!(t, "uno ");
        let (mut t, mut s) = with("uno dos tres", 4, 4);
        run(&mut t, &mut s, opts, Cmd::DeleteWord);
        assert_eq!(t, "uno tres");
        let (mut t, mut s) = with("DOMINIO\\usuario", 15, 15);
        run(&mut t, &mut s, opts, Cmd::BackspaceWord);
        assert_eq!(t, "DOMINIO\\");
        run(&mut t, &mut s, opts, Cmd::BackspaceWord);
        assert_eq!(t, "DOMINIO");
    }

    #[test]
    fn shift_extends_and_plain_moves_collapse_the_selection() {
        let opts = EditOpts::default();
        let (mut t, mut s) = with("hola mundo", 4, 4);
        run(&mut t, &mut s, opts, mv(Motion::Right, true));
        run(&mut t, &mut s, opts, mv(Motion::WordRight, true));
        assert_eq!(s.range(&t), 4..10);
        assert_eq!((s.anchor(&t), s.cursor(&t)), (4, 10));
        run(&mut t, &mut s, opts, mv(Motion::Home, true));
        assert_eq!((s.anchor(&t), s.cursor(&t)), (4, 0));
        run(&mut t, &mut s, opts, mv(Motion::Right, false));
        assert_eq!(s.range(&t), 4..4, "Right collapses to the selection end");
        s.set(&t, 2, 6);
        run(&mut t, &mut s, opts, mv(Motion::Left, false));
        assert_eq!(s.range(&t), 2..2, "Left collapses to the selection start");
        run(&mut t, &mut s, opts, mv(Motion::End, false));
        assert_eq!(s.range(&t), 10..10);
        run(&mut t, &mut s, opts, mv(Motion::DocStart, true));
        assert_eq!(s.range(&t), 0..10);
    }

    #[test]
    fn select_all_and_clipboard_commands() {
        let opts = EditOpts::default();
        let (mut t, mut s) = with("hola mundo", 0, 0);
        run(&mut t, &mut s, opts, Cmd::SelectAll);
        assert_eq!(s.range(&t), 0..10);
        s.set(&t, 5, 10);
        let copied = run(&mut t, &mut s, opts, Cmd::Copy);
        assert_eq!(copied.clipboard.as_deref(), Some("mundo"));
        assert!(copied.handled && !copied.changed);
        assert_eq!(t, "hola mundo");
        let cut = run(&mut t, &mut s, opts, Cmd::Cut);
        assert_eq!(cut.clipboard.as_deref(), Some("mundo"));
        assert!(cut.changed);
        assert_eq!(t, "hola ");
        let pasted =
            Editor::new(&mut t, &mut s, opts).run(Cmd::Paste, || Some("tú\nsegunda".into()));
        assert!(pasted.changed);
        assert_eq!(t, "hola tú", "a single-line field pastes the first line");
        let none = Editor::new(&mut t, &mut s, opts).run(Cmd::Paste, || None);
        assert!(none.handled && !none.changed);
    }

    #[test]
    fn copy_without_a_selection_is_not_handled() {
        let (mut t, mut s) = with("abc", 3, 3);
        assert!(!run(&mut t, &mut s, EditOpts::default(), Cmd::Copy).handled);
    }

    #[test]
    fn secret_fields_neither_copy_nor_cut_but_do_paste() {
        let opts = EditOpts {
            secret: true,
            ..EditOpts::default()
        };
        let (mut t, mut s) = with("secreto", 0, 7);
        for cmd in [Cmd::Copy, Cmd::Cut] {
            let out = run(&mut t, &mut s, opts, cmd);
            assert_eq!(
                out,
                Outcome {
                    handled: true,
                    changed: false,
                    clipboard: None
                }
            );
            assert_eq!(t, "secreto");
        }
        let out = Editor::new(&mut t, &mut s, opts).run(Cmd::Paste, || Some("nueva".into()));
        assert!(out.changed);
        assert_eq!(t, "nueva");
        assert!(s.undo.is_empty(), "secrets keep no history");
        assert!(!run(&mut t, &mut s, opts, Cmd::Undo).changed);
        assert_eq!(t, "nueva");
    }

    #[test]
    fn masking_maps_offsets_both_ways() {
        let t = "añ😀";
        assert_eq!(masked(t), "•••");
        assert_eq!(mask_offset(t, 0), 0);
        assert_eq!(mask_offset(t, 1), 3);
        assert_eq!(mask_offset(t, 3), 6);
        assert_eq!(mask_offset(t, t.len()), 9);
        assert_eq!(unmask_offset(t, 0), 0);
        assert_eq!(unmask_offset(t, 3), 1);
        assert_eq!(unmask_offset(t, 6), 3);
        assert_eq!(unmask_offset(t, 99), t.len());
    }

    #[test]
    fn double_and_triple_click_select_word_and_all() {
        let opts = EditOpts::default();
        let (mut t, mut s) = with("ana.perez@contoso.edu", 0, 0);
        Editor::new(&mut t, &mut s, opts).click(5, 2, false);
        assert_eq!(&t[s.range(&t)], "perez");
        Editor::new(&mut t, &mut s, opts).click(3, 2, false);
        assert_eq!(&t[s.range(&t)], ".");
        Editor::new(&mut t, &mut s, opts).click(5, 3, false);
        assert_eq!(s.range(&t), 0..t.len());
        Editor::new(&mut t, &mut s, opts).click(7, 1, false);
        assert_eq!(s.range(&t), 7..7);
        Editor::new(&mut t, &mut s, opts).click(12, 1, true);
        assert_eq!(s.range(&t), 7..12);
        Editor::new(&mut t, &mut s, opts).drag_to(2);
        assert_eq!((s.anchor(&t), s.cursor(&t)), (7, 2));
        let (mut t, mut s) = with("a b", 0, 0);
        Editor::new(&mut t, &mut s, opts).click(3, 2, false);
        assert_eq!(
            &t[s.range(&t)],
            "b",
            "a click past the end picks the last word"
        );
        let (mut t, mut s) = with("a  b", 0, 0);
        Editor::new(&mut t, &mut s, opts).click(2, 2, false);
        assert_eq!(&t[s.range(&t)], "  ");
    }

    #[test]
    fn undo_and_redo_group_typing_and_restore_the_selection() {
        let opts = EditOpts::default();
        let (mut t, mut s) = with("", 0, 0);
        for ch in ["a", "b", "c"] {
            Editor::new(&mut t, &mut s, opts).insert(ch);
        }
        assert_eq!(t, "abc");
        run(&mut t, &mut s, opts, mv(Motion::Left, false));
        Editor::new(&mut t, &mut s, opts).insert("X");
        assert_eq!(t, "abXc");
        run(&mut t, &mut s, opts, Cmd::Undo);
        assert_eq!(t, "abc");
        run(&mut t, &mut s, opts, Cmd::Undo);
        assert_eq!(t, "");
        run(&mut t, &mut s, opts, Cmd::Redo);
        assert_eq!(t, "abc");
        run(&mut t, &mut s, opts, Cmd::Redo);
        assert_eq!(t, "abXc");
        run(&mut t, &mut s, opts, Cmd::Redo);
        assert_eq!(t, "abXc", "nothing left to redo");
        s.set(&t, 0, 2);
        run(&mut t, &mut s, opts, Cmd::Backspace);
        assert_eq!(t, "Xc");
        run(&mut t, &mut s, opts, Cmd::Undo);
        assert_eq!((t.as_str(), s.range(&t)), ("abXc", 0..2));
    }

    #[test]
    fn command_mapping_covers_the_documented_keys() {
        let m = |key, shift, ctrl| command_for_key(key, shift, ctrl, false);
        assert_eq!(m("left", false, false), Some(mv(Motion::Left, false)));
        assert_eq!(m("left", true, true), Some(mv(Motion::WordLeft, true)));
        assert_eq!(m("right", false, true), Some(mv(Motion::WordRight, false)));
        assert_eq!(m("home", true, false), Some(mv(Motion::Home, true)));
        assert_eq!(m("end", false, true), Some(mv(Motion::DocEnd, false)));
        assert_eq!(m("backspace", false, true), Some(Cmd::BackspaceWord));
        assert_eq!(m("delete", false, false), Some(Cmd::Delete));
        assert_eq!(m("a", false, true), Some(Cmd::SelectAll));
        assert_eq!(m("V", false, true), Some(Cmd::Paste));
        assert_eq!(m("z", true, true), Some(Cmd::Redo));
        assert_eq!(m("y", false, true), Some(Cmd::Redo));
        assert_eq!(m("a", false, false), None, "plain letters are text");
        assert_eq!(m("enter", false, false), None);
        assert_eq!(m("tab", false, false), None);
        assert_eq!(
            m("up", false, false),
            None,
            "single-line Up/Down move fields"
        );
        assert_eq!(
            command_for_key("down", true, false, true),
            Some(mv(Motion::Down, true))
        );
    }

    #[test]
    fn multiline_up_down_home_end_work_per_line() {
        let opts = EditOpts {
            multiline: true,
            ..EditOpts::default()
        };
        let text = "línea uno\nñ\ntercera línea";
        let (mut t, mut s) = with(text, 0, 7);
        run(&mut t, &mut s, opts, mv(Motion::Down, false));
        assert_eq!(
            s.cursor(&t),
            "línea uno\nñ".len(),
            "short line: clamp to its end"
        );
        run(&mut t, &mut s, opts, mv(Motion::Down, false));
        assert_eq!(
            s.cursor(&t),
            "línea uno\nñ\n".len() + 1,
            "column 1 of the last line"
        );
        run(&mut t, &mut s, opts, mv(Motion::Down, false));
        assert_eq!(
            s.cursor(&t),
            t.len(),
            "Down on the last line goes to the end"
        );
        run(&mut t, &mut s, opts, mv(Motion::Up, false));
        run(&mut t, &mut s, opts, mv(Motion::Up, false));
        run(&mut t, &mut s, opts, mv(Motion::Up, false));
        assert_eq!(s.cursor(&t), 0, "Up on the first line goes to the start");
        s.set(&t, 12, 12);
        run(&mut t, &mut s, opts, mv(Motion::Home, false));
        assert_eq!(s.cursor(&t), "línea uno\n".len());
        run(&mut t, &mut s, opts, mv(Motion::End, true));
        assert_eq!(s.range(&t), "línea uno\n".len().."línea uno\nñ".len());
        run(&mut t, &mut s, opts, mv(Motion::DocEnd, false));
        assert_eq!(s.cursor(&t), t.len());
    }

    #[test]
    fn multiline_accepts_newlines_and_normalizes_pasted_line_endings() {
        let opts = EditOpts {
            multiline: true,
            normalize_newlines: true,
            ..EditOpts::default()
        };
        let (mut t, mut s) = with("A", 1, 1);
        assert!(Editor::new(&mut t, &mut s, opts).insert("\n"));
        let out = Editor::new(&mut t, &mut s, opts).run(Cmd::Paste, || Some("B\r\nC\rD\n".into()));
        assert!(out.changed);
        assert_eq!(t, "A\nB\nC\nD\n");
        assert_eq!(s.cursor(&t), t.len());
    }

    #[test]
    fn utf16_offsets_convert_both_ways() {
        let t = "e🙂漢";
        assert_eq!(utf16_from_utf8(t, 0), 0);
        assert_eq!(utf16_from_utf8(t, 1), 1);
        assert_eq!(utf16_from_utf8(t, 5), 3);
        assert_eq!(utf16_from_utf8(t, t.len()), 4);
        assert_eq!(utf8_from_utf16(t, 3), 5);
        assert_eq!(utf8_from_utf16(t, 99), t.len());
        assert_eq!(range_from_utf16(t, &(1..3)), 1..5);
        assert_eq!(range_to_utf16(t, &(1..5)), 1..3);
    }

    #[test]
    fn ime_composition_replaces_the_mark_and_commits_text() {
        let opts = EditOpts::default();
        let (mut t, mut s) = with("A🙂Z", 1, 1);
        let mut e = Editor::new(&mut t, &mut s, opts);
        assert!(e.replace_and_mark(Some(1..5), "é", Some(1..1)));
        assert_eq!(*e.text, "AéZ");
        assert_eq!(e.state.marked, Some(1..3));
        assert!(e.replace_and_mark(None, "ñ", None));
        assert_eq!(*e.text, "AñZ");
        assert_eq!(e.state.marked, Some(1..3));
        assert!(e.replace(None, "ñu"));
        assert_eq!(*e.text, "AñuZ");
        assert_eq!(e.state.marked, None);
        assert_eq!(e.cursor(), 4);
        assert!(e.replace_and_mark(None, "", None));
        assert_eq!(e.state.marked, None);
    }

    #[test]
    fn reveal_keeps_the_caret_inside_the_viewport() {
        assert_eq!(reveal(0, 10, 100, 50, 2), 0);
        assert_eq!(reveal(0, 150, 100, 300, 2), 52);
        assert_eq!(reveal(52, 20, 100, 300, 2), 20);
        assert_eq!(reveal(40, 60, 100, 300, 2), 40);
        assert_eq!(reveal(500, 10, 100, 120, 2), 10);
        assert_eq!(reveal(30, 5, 100, 80, 2), 0, "short content never scrolls");
    }
}
