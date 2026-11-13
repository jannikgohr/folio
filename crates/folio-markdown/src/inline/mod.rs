pub(crate) mod entity;
pub(crate) mod map;
pub(crate) mod parse;
pub(crate) mod serialize;

/// Atom kinds the inline syntax knows.
pub mod atom {
    pub const WIKILINK: &str = "wikilink";
    pub const IMAGE: &str = "image";
    /// One raw HTML tag or comment, kept as source in `source`.
    pub const HTML: &str = "html";
}
