//! What the editor asks its host for, beyond completion.

use std::ops::Range;
use std::sync::Arc;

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

/// A picture as pixels: `width * height` of them, row by row, four bytes
/// each for red, green, blue and alpha, with alpha not multiplied in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
}

/// A formula as a picture.
#[derive(Clone, Debug, PartialEq)]
pub struct Formula {
    pub picture: Picture,
    /// How many pixels of the picture make one unit of the text around
    /// it. A picture made at twice the size stays sharp on a dense screen.
    pub scale: f32,
    /// How many rows of pixels at the bottom of the picture hang below
    /// the line the formula is written on. In a line of text the picture
    /// is put so that this line meets the line of the text.
    pub descent: f32,
}

/// Draws math. Formulas are stored as LaTeX, and what turns them into a
/// picture is the host's, since it is a lot of code. A view calls this
/// for the formulas on the screen and keeps what it gets.
pub trait MathRenderer {
    /// The picture of `latex`. `display` says that the formula stands on
    /// lines of its own and not in a line of text. `size` is the size of
    /// the text around it, and `scale` says how many pixels of the screen
    /// one unit of that size is, so the picture can be made as fine as the
    /// screen. An error is shown in the place of the picture.
    fn render(&self, latex: &str, display: bool, size: f32, scale: f32) -> Result<Formula, String>;
}

/// The files a note refers to. Folio reads no image formats and knows no
/// folders. The host does both.
pub trait Assets {
    /// The picture for the `src` of an image, if the host has it at hand.
    /// A view asks every time it lays the image out, so the host keeps
    /// what it decoded. For a picture that is still loading it answers
    /// `None`, and the view shows the image as text until it is asked to
    /// look again.
    fn picture(&self, src: &str) -> Option<Picture>;

    /// Keep a file the user brought, such as a pasted picture, and say
    /// how a note refers to it. `None` when the host cannot keep it.
    fn store(&self, name: &str, bytes: &[u8]) -> Option<String>;
}

/// A keyboard that edits the text itself instead of sending keys, as the
/// soft keyboards of Android do. It keeps a copy of the text around the
/// caret, see [`InputState`](crate::InputState). What it makes of the copy
/// comes back through the view. This trait is the other direction.
pub trait SoftKeyboard {
    /// The text around the caret is now `state`, and the keyboard did not
    /// make it so: the caret went to another block, a command ran, or
    /// typing did more than put a letter in.
    fn update(&self, state: &crate::InputState);

    /// Bring the keyboard up, or put it away.
    fn show(&self, visible: bool);
}
