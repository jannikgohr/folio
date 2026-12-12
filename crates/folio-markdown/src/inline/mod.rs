pub(crate) mod entity;
pub(crate) mod fence;
pub(crate) mod map;
pub(crate) mod parse;
pub(crate) mod serialize;
pub(crate) mod syntax;

/// Atom kinds the inline syntax knows.
pub mod atom {
    pub const WIKILINK: &str = "wikilink";
    pub const IMAGE: &str = "image";
    /// A user named with `@`, as `user`.
    pub const MENTION: &str = "mention";
    /// A formula in a line of text, as LaTeX in `source`.
    pub const MATH: &str = "math";
    /// One raw HTML tag or comment, kept as source in `source`.
    pub const HTML: &str = "html";
}
