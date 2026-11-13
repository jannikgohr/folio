//! What the editor asks its host for, beyond completion.

use std::ops::Range;

/// What a stretch of code is, for coloring.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Token {
    Keyword,
    String,
    Comment,
    Number,
    /// A type, a function or another name the language sets apart.
    Name,
}

/// Colors code blocks. Folio ships no highlighter of its own. A host that
/// has one, such as a tree-sitter or syntect setup, hands it in here.
pub trait Highlighter {
    /// The tokens of `code`, as byte ranges. `info` is the info string of
    /// the code block, which starts with the language. Ranges that overlap
    /// or lie outside the code are ignored.
    fn highlight(&self, info: &str, code: &str) -> Vec<(Range<usize>, Token)>;
}

/// Checks prose as the user types: spelling, style, whatever the host
/// has. A view calls it for the blocks on the screen whose text changed.
///
/// This is for checkers that answer at once. One that takes its time, or
/// asks a server, does not go through this trait. It reads
/// [`Editor::segments`](crate::Editor::segments) when it likes and hands
/// its findings to [`Editor::set_diagnostics`](crate::Editor::set_diagnostics).
pub trait Checker {
    fn check(&self, segment: &crate::Segment) -> Vec<crate::Finding>;
}
