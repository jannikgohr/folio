//! Markdown for Folio. For now this is the inline half: the parser and
//! serializer that the block buffer runs on every keystroke.

mod inline;

pub use inline::atom;
pub use inline::map::OffsetMap;
pub use inline::parse::{Construct, ConstructKind, ParsedInline, parse_inline};
pub use inline::serialize::serialize_inline;
