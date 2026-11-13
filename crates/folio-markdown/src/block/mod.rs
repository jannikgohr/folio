//! Whole files: blocks in, blocks out.

pub(crate) mod export;
pub(crate) mod import;
mod wrap;

/// Block attributes the Markdown syntax carries.
pub mod attr {
    /// Heading level, 1 to 6.
    pub const LEVEL: &str = "level";
    /// `true` on a numbered list item. Absent on a bullet.
    pub const ORDERED: &str = "ordered";
    /// On a numbered item that starts a list: the number it starts with.
    pub const START: &str = "start";
    /// Present on a task item.
    pub const CHECKED: &str = "checked";
    /// How the columns of a table are aligned: one letter per column, `l`
    /// for left, `c` for center, `r` for right and `-` for no alignment.
    /// Absent when no column has one.
    pub const ALIGN: &str = "align";
    /// The info string of a code block, such as its language.
    pub const INFO: &str = "info";
}

/// The line that stands for a block without text.
pub(crate) const EMPTY: &str = "<br>";
