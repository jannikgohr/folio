//! The spelling of a block that Markdown has no syntax for: a kind an
//! extension added, an attribute without a place, or text and children
//! where the syntax of the kind takes none.
//!
//! ```text
//! <div data-block="callout" data-text data-tone="warn" data-level=2>
//!
//! The text of the block.
//!
//! Its children.
//!
//! </div>
//! ```
//!
//! The first attribute names the kind. `data-text` without a value says
//! that the first block inside is the text of the block itself. A string
//! stands in quotes, a number and `true` or `false` stand bare. Both tags
//! are HTML blocks to any other Markdown reader, and what is between them
//! is Markdown.

use folio_model::{AttrValue, Attrs, Block, is_name};

use crate::inline::entity::decode;
use crate::inline::serialize::encode_value;

pub(crate) const CLOSE: &str = "</div>";

const OPEN: &str = "<div data-block=\"";

/// What an opening tag says.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Open {
    pub kind: String,
    pub attrs: Attrs,
    /// The first block inside is the text of this block.
    pub text: bool,
}

/// The opening tag for a block, or `None` when its kind or an attribute
/// has a name the spelling cannot carry.
pub(crate) fn open_tag(block: &Block) -> Option<String> {
    if !is_name(&block.kind) || !block.attrs.keys().all(|key| is_name(key)) {
        return None;
    }
    let mut out = format!("{OPEN}{}\"", block.kind);
    if !block.text.is_empty() {
        out.push_str(" data-text");
    }
    for (key, value) in &block.attrs {
        out.push_str(" data-");
        out.push_str(key);
        out.push('=');
        match value {
            AttrValue::Str(value) => {
                out.push('"');
                encode_value(value, &mut out);
                out.push('"');
            }
            AttrValue::Bool(value) => out.push_str(&value.to_string()),
            AttrValue::Int(value) => out.push_str(&value.to_string()),
        }
    }
    out.push('>');
    Some(out)
}

/// Read a line as an opening tag.
pub(crate) fn parse_open(line: &str) -> Option<Open> {
    let rest = line.strip_prefix(OPEN)?;
    let (kind, mut rest) = rest.split_once('"')?;
    let mut open = Open { kind: kind.to_owned(), attrs: Attrs::new(), text: false };
    if !is_name(kind) {
        return None;
    }
    while rest != ">" {
        rest = rest.strip_prefix(" data-")?;
        let key_len = rest.find(['=', ' ', '>'])?;
        let key = &rest[..key_len];
        rest = &rest[key_len..];
        let Some(value) = rest.strip_prefix('=') else {
            // The one attribute without a value.
            if key != "text" || open.text {
                return None;
            }
            open.text = true;
            continue;
        };
        let value = if let Some(quoted) = value.strip_prefix('"') {
            let (quoted, after) = quoted.split_once('"')?;
            rest = after;
            AttrValue::Str(decode(quoted))
        } else {
            let len = value.find([' ', '>'])?;
            rest = &value[len..];
            match &value[..len] {
                "true" => AttrValue::Bool(true),
                "false" => AttrValue::Bool(false),
                // Only the one way a number is written out.
                number => AttrValue::Int(number.parse().ok().filter(|n: &i64| n.to_string() == number)?),
            }
        };
        // A repeated attribute has no single meaning.
        if !is_name(key) || open.attrs.insert(key.to_owned(), value).is_some() {
            return None;
        }
    }
    Some(open)
}
