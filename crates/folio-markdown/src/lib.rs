//! Markdown for Folio: the inline parser and serializer that the block
//! buffer runs on every keystroke, and import and export of whole files.

mod block;
mod file;
mod inline;

pub use block::attr;
pub use block::export::{ExportError, canonical, export, export_checked};
pub use block::import::import;
pub use file::{SaveError, load, save};

pub use inline::atom;
pub use inline::fence::{Fence, parse_divider, parse_fenced, serialize_fenced};
pub use inline::map::OffsetMap;
pub use inline::parse::{
    Construct, ConstructKind, LinkRefs, ParsedInline, parse_inline, parse_inline_with, parse_plain,
};
pub use inline::serialize::serialize_inline;
pub use inline::syntax::{InlineSyntax, Math, Mentions, Syntax, Wikilinks};
