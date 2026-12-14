//! The headings of a document, for an outline.

use folio_markdown::attr;
use folio_model::{AttrValue, BlockId, Span, Tree, kind};

use crate::look::label;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    pub block: BlockId,
    pub level: u8,
    /// The text as it reads, with each atom as the text it shows.
    pub text: String,
}

/// Every heading of `tree` in document order, also those in quotes,
/// callouts and list items.
pub fn headings(tree: &Tree) -> Vec<Heading> {
    tree.iter()
        .filter(|node| node.kind == kind::HEADING)
        .map(|node| {
            let level = match node.attrs.get(attr::LEVEL) {
                Some(AttrValue::Int(level)) => (*level).clamp(1, 6) as u8,
                _ => 1,
            };
            let mut text = String::new();
            for span in node.text.spans() {
                match span {
                    Span::Text { text: part, .. } => text.push_str(part),
                    Span::Atom { atom, .. } => text.push_str(&label(atom)),
                }
            }
            Heading { block: node.id.clone(), level, text }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Editor, note_syntax};

    #[test]
    fn headings_read_in_order_with_their_level_and_plain_text() {
        let editor = Editor::open(
            "# A **bold** [[Note|title]]\n\ntext\n\n### `c`\n\n> [!tip]\n> ## In a callout\n\n- item\n\n  ###### Deep\n",
            note_syntax(false),
        );
        let headings: Vec<_> =
            headings(&editor.doc().tree()).into_iter().map(|heading| (heading.level, heading.text)).collect();
        assert_eq!(
            headings,
            [
                (1, "A bold title".to_owned()),
                (3, "c".to_owned()),
                (2, "In a callout".to_owned()),
                (6, "Deep".to_owned()),
            ]
        );
    }
}
