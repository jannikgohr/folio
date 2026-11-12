pub(crate) mod map;
pub(crate) mod parse;
pub(crate) mod serialize;

/// Atom kinds the inline syntax knows.
pub mod atom {
    pub const WIKILINK: &str = "wikilink";
    pub const IMAGE: &str = "image";
}
