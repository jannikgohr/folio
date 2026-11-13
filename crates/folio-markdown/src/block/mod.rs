//! Whole files: blocks in, blocks out.

pub(crate) mod export;
pub(crate) mod import;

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
    /// The info string of a code block, such as its language.
    pub const INFO: &str = "info";
}

/// The line that stands for a block without text.
pub(crate) const EMPTY: &str = "<br>";
