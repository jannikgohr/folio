//! Text input from a keyboard that edits the text itself.
//!
//! A desktop input method hands over finished text. The keyboards of
//! Android work the other way round: they read the text around the caret
//! and change it, to compose a word, to correct the one before it or to
//! take a suggestion. The editor shows such a keyboard the Markdown of the
//! block under the caret, and takes back what the keyboard made of it.

use std::ops::Range;

use crate::buffer::{BufferSelection, EditorError, next_boundary, previous_boundary};
use crate::editor::Editor;

type Result<T> = std::result::Result<T, EditorError>;

/// What a keyboard sees and edits: the text of the block under the caret
/// and the selection in it, in bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InputState {
    pub text: String,
    pub selection: BufferSelection,
    /// The part the keyboard is still composing. The editor keeps it as
    /// ordinary text. A view underlines it.
    pub composing: Option<Range<usize>>,
}

impl InputState {
    /// Whether every offset lies in the text and on a character.
    fn is_valid(&self) -> bool {
        let at = |offset: usize| self.text.is_char_boundary(offset);
        let composing = self.composing.as_ref().is_none_or(|range| range.start <= range.end && at(range.end));
        at(self.selection.anchor) && at(self.selection.head) && composing
    }
}

impl Editor {
    fn current_input_selection(&self, buffer: &crate::buffer::BlockBuffer) -> BufferSelection {
        match self.far_anchor {
            Some(_) => BufferSelection::caret(buffer.selection().head),
            None => buffer.selection(),
        }
    }

    /// The text to show a keyboard, or `None` when no block has the caret.
    /// A selection that reaches into other blocks shows as a caret at its
    /// head, since the keyboard only sees one block.
    pub fn input_state(&self) -> Option<InputState> {
        let buffer = self.buffer.as_ref()?;
        let selection = self.current_input_selection(buffer);
        Some(InputState { text: buffer.text().to_owned(), selection, composing: None })
    }

    /// Take over what a keyboard made of the text it was shown.
    ///
    /// A change at the caret counts as typing, so brackets pair, a list
    /// marker turns the block into a list item and a line break splits the
    /// block. Any other change replaces the text it touched.
    ///
    /// Returns whether the editor now holds exactly `state`. When it does
    /// not, because typing did more than put the text in, the keyboard has
    /// to be shown [`input_state`](Editor::input_state) again.
    pub fn apply_input(&mut self, state: &InputState) -> Result<bool> {
        let buffer = self.buffer.as_ref().ok_or(EditorError::NoFocus)?;
        if !state.is_valid() {
            return Err(EditorError::InvalidRange(state.selection.range()));
        }
        if buffer.text() != state.text {
            let shown_selection = self.current_input_selection(buffer);
            let across = self.far_anchor.is_some();
            let (range, inserted) = changed(buffer.text(), &state.text, shown_selection, state);
            let selected = shown_selection.range();
            let caret = selected.start;
            if across || range == selected {
                // Typed over the selection, or at the caret.
                match inserted.is_empty() {
                    true => self.backspace()?,
                    false => self.type_text(inserted)?,
                }
            } else if !inserted.is_empty() || !selected.is_empty() {
                // A line break is still a key, also when it comes along
                // with a correction further up.
                let (line, rest) = inserted.split_once('\n').map_or((inserted, None), |(a, b)| (a, Some(b)));
                self.replace(range, line)?;
                if let Some(rest) = rest {
                    self.enter()?;
                    self.type_text(rest)?;
                }
            } else if Some(range.start) == previous_boundary(buffer.text(), caret) && range.end == caret {
                self.backspace()?;
            } else if range.start == caret && Some(range.end) == next_boundary(buffer.text(), caret) {
                self.delete()?;
            } else {
                self.replace(range, "")?;
            }
        }
        // The keyboard may also have moved the caret.
        let buffer = self.buffer.as_ref().ok_or(EditorError::NoFocus)?;
        let now_selection = self.current_input_selection(buffer);
        if buffer.text() == state.text && now_selection != state.selection {
            self.set_selection(state.selection)?;
        }
        let buffer = self.buffer.as_ref().ok_or(EditorError::NoFocus)?;
        let now_selection = self.current_input_selection(buffer);
        Ok(buffer.text() == state.text && now_selection == state.selection)
    }

    /// Type text that may hold line breaks.
    fn type_text(&mut self, text: &str) -> Result<()> {
        for (index, line) in text.split('\n').enumerate() {
            if index > 0 {
                self.enter()?;
            }
            if !line.is_empty() {
                self.insert(line)?;
            }
        }
        Ok(())
    }
}

/// The one stretch that differs between `old` and `new`: its range in
/// `old` and the text that stands there in `new`.
///
/// Where the same letter repeats, several stretches explain the change.
/// "aa" to "aaa" may have gained its letter anywhere. The carets settle
/// it: a keyboard leaves the caret behind what it typed, so the text
/// behind the new caret is taken as untouched first. If that does not
/// describe typing at the old caret, the shortest stretch is taken.
fn changed<'a>(
    old: &str,
    new: &'a str,
    shown_selection: BufferSelection,
    state: &InputState,
) -> (Range<usize>, &'a str) {
    let behind_caret = new.len() - state.selection.range().end;
    let typed = stretch(old, new, behind_caret);
    let selected = shown_selection.range();
    let at_caret = typed.0 == selected || (typed.1.is_empty() && typed.0.end == selected.start);
    if at_caret { typed } else { stretch(old, new, usize::MAX) }
}

/// The differing stretch when at most `tail` bytes at the end are taken
/// as the same.
fn stretch<'a>(old: &str, new: &'a str, tail: usize) -> (Range<usize>, &'a str) {
    let shorter = old.len().min(new.len());
    let same = |(a, b): (&u8, &u8)| a == b;
    let (old_bytes, new_bytes) = (old.as_bytes(), new.as_bytes());
    let (suffix, prefix);
    if tail == usize::MAX {
        prefix = floor(old, old_bytes.iter().zip(new_bytes).take_while(|&pair| same(pair)).count());
        let rest = shorter - prefix;
        let count =
            old_bytes.iter().rev().zip(new_bytes.iter().rev()).take(rest).take_while(|&pair| same(pair));
        suffix = old.len() - ceil(old, old.len() - count.count());
    } else {
        let count = old_bytes
            .iter()
            .rev()
            .zip(new_bytes.iter().rev())
            .take(tail.min(shorter))
            .take_while(|&pair| same(pair));
        suffix = old.len() - ceil(old, old.len() - count.count());
        let rest = shorter - suffix;
        prefix =
            floor(old, old_bytes.iter().zip(new_bytes).take(rest).take_while(|&pair| same(pair)).count());
    }
    (prefix..old.len() - suffix, &new[prefix..new.len() - suffix])
}

/// The character boundary at or before `at`.
fn floor(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The character boundary at or behind `at`.
fn ceil(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at += 1;
    }
    at
}
