//! Inline content of a block: text and atoms, each carrying a set of marks.

use std::collections::BTreeMap;
use std::sync::Arc;

/// The value of a mark. Most marks are plain switches, links carry attributes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MarkValue {
    On,
    Attrs(BTreeMap<String, String>),
}

/// Marks by name. A name appears at most once, so a character cannot be
/// inside two different links.
pub type Marks = BTreeMap<String, MarkValue>;

pub mod mark {
    pub const STRONG: &str = "strong";
    pub const EM: &str = "em";
    pub const STRIKE: &str = "strike";
    pub const CODE: &str = "code";
    pub const LINK: &str = "link";
}

/// Whether `name` can name a mark, an atom kind or an attribute: an ASCII
/// letter followed by letters, digits, `-` or `_`. The generic Markdown
/// spelling of marks and atoms relies on this.
pub fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn valid_marks(marks: &Marks) -> bool {
    marks.iter().all(|(name, value)| {
        is_name(name)
            && match value {
                MarkValue::On => true,
                // A mark without attributes is `On`.
                MarkValue::Attrs(attrs) => !attrs.is_empty() && attrs.keys().all(|key| is_name(key)),
            }
    })
}

/// An inline node that counts as one unit, such as a wikilink or an image.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Atom {
    pub kind: String,
    pub attrs: BTreeMap<String, String>,
}

impl Atom {
    pub fn new(kind: impl Into<String>) -> Self {
        Atom { kind: kind.into(), attrs: BTreeMap::new() }
    }

    pub fn with(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.attrs.insert(key.into(), value.into());
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Span {
    Text { text: String, marks: Marks },
    Atom { atom: Atom, marks: Marks },
}

impl Span {
    pub fn marks(&self) -> &Marks {
        match self {
            Span::Text { marks, .. } | Span::Atom { marks, .. } => marks,
        }
    }

    /// Length in offset units: UTF-8 bytes for text, one for an atom.
    pub fn len(&self) -> u32 {
        match self {
            Span::Text { text, .. } => text.len() as u32,
            Span::Atom { .. } => 1,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// One character or one atom, borrowed from an [`Inline`].
#[derive(Clone, Copy, Debug)]
pub struct Unit<'a> {
    pub kind: UnitKind<'a>,
    pub marks: &'a Marks,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitKind<'a> {
    Char(char),
    Atom(&'a Atom),
}

impl UnitKind<'_> {
    /// Length in offset units. A unit is never empty.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> u32 {
        match self {
            UnitKind::Char(c) => c.len_utf8() as u32,
            UnitKind::Atom(_) => 1,
        }
    }
}

/// A block's inline content. Adjacent text with equal marks is always one
/// span and no span is empty, so two values are equal exactly when they
/// describe the same content.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inline {
    /// Shared, so that a clone costs nothing. The tree is rebuilt after
    /// every change to its structure and clones the text of every block.
    spans: Arc<Vec<Span>>,
}

impl Inline {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn plain(text: &str) -> Self {
        let mut inline = Self::new();
        inline.push_text(text, &Marks::new());
        inline
    }

    pub fn spans(&self) -> &[Span] {
        &self.spans
    }

    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    pub fn len(&self) -> u32 {
        self.spans.iter().map(Span::len).sum()
    }

    pub fn push_text(&mut self, text: &str, marks: &Marks) {
        if text.is_empty() {
            return;
        }
        if let Some(Span::Text { text: last, marks: last_marks }) = Arc::make_mut(&mut self.spans).last_mut()
            && last_marks == marks
        {
            last.push_str(text);
            return;
        }
        Arc::make_mut(&mut self.spans).push(Span::Text { text: text.to_owned(), marks: marks.clone() });
    }

    pub fn push_char(&mut self, c: char, marks: &Marks) {
        self.push_text(c.encode_utf8(&mut [0; 4]), marks);
    }

    pub fn push_atom(&mut self, atom: Atom, marks: &Marks) {
        Arc::make_mut(&mut self.spans).push(Span::Atom { atom, marks: marks.clone() });
    }

    pub fn push_unit(&mut self, unit: Unit<'_>) {
        match unit.kind {
            UnitKind::Char(c) => self.push_char(c, unit.marks),
            UnitKind::Atom(atom) => self.push_atom(atom.clone(), unit.marks),
        }
    }

    pub fn units(&self) -> Vec<Unit<'_>> {
        let mut units = Vec::new();
        for span in self.spans.iter() {
            match span {
                Span::Text { text, marks } => {
                    units.extend(text.chars().map(|c| Unit { kind: UnitKind::Char(c), marks }));
                }
                Span::Atom { atom, marks } => {
                    units.push(Unit { kind: UnitKind::Atom(atom), marks });
                }
            }
        }
        units
    }

    /// The content between two offsets. An offset inside a character moves
    /// to the character's start.
    pub fn slice(&self, range: std::ops::Range<u32>) -> Inline {
        if range.start >= range.end || self.spans.is_empty() {
            return Inline::new();
        }
        let mut out = Inline::new();
        let mut offset = 0u32;
        for span in self.spans.iter() {
            let len = span.len();
            let span_end = offset + len;
            if offset >= range.end {
                break;
            }
            if span_end > range.start {
                match span {
                    Span::Text { text, marks } => {
                        let rel_start = range.start.saturating_sub(offset) as usize;
                        let rel_end = (range.end - offset).min(len) as usize;
                        let lo = ceil_char_boundary(text, rel_start);
                        let hi = ceil_char_boundary(text, rel_end);
                        if lo < hi {
                            out.push_text(&text[lo..hi], marks);
                        }
                    }
                    Span::Atom { atom, marks } => {
                        if offset >= range.start && offset < range.end {
                            out.push_atom(atom.clone(), marks);
                        }
                    }
                }
            }
            offset = span_end;
        }
        out
    }

    /// Add `other` to the end.
    pub fn append(&mut self, other: &Inline) {
        if other.is_empty() {
            return;
        }
        if self.is_empty() {
            *self = other.clone();
            return;
        }
        for span in other.spans.iter() {
            match span {
                Span::Text { text, marks } => self.push_text(text, marks),
                Span::Atom { atom, marks } => self.push_atom(atom.clone(), marks),
            }
        }
    }

    /// Whether a document can store this content as it is. Names of marks,
    /// atom kinds and attributes must pass [`is_name`], and a mark value
    /// with attributes must have at least one. Content read from a document
    /// is always valid.
    pub fn is_valid(&self) -> bool {
        self.spans.iter().all(|span| {
            valid_marks(span.marks())
                && match span {
                    Span::Text { .. } => true,
                    Span::Atom { atom, .. } => {
                        is_name(&atom.kind) && atom.attrs.keys().all(|key| is_name(key))
                    }
                }
        })
    }

    /// The text with every atom replaced by U+FFFC.
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for span in self.spans.iter() {
            match span {
                Span::Text { text, .. } => out.push_str(text),
                Span::Atom { .. } => out.push('\u{FFFC}'),
            }
        }
        out
    }

    /// The same characters and atoms with all marks removed.
    pub fn without_marks(&self) -> Inline {
        if self.spans.iter().all(|span| span.marks().is_empty()) {
            return self.clone();
        }
        let empty = Marks::new();
        let mut out = Inline::new();
        for span in self.spans.iter() {
            match span {
                Span::Text { text, .. } => out.push_text(text, &empty),
                Span::Atom { atom, .. } => out.push_atom(atom.clone(), &empty),
            }
        }
        out
    }
}

fn ceil_char_boundary(s: &str, mut index: usize) -> usize {
    let len = s.len();
    if index >= len {
        return len;
    }
    while index < len && !s.is_char_boundary(index) {
        index += 1;
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slice_matches_unit_semantics_across_utf8_and_atoms() {
        let mut inline = Inline::new();
        let bold = Marks::from([(mark::STRONG.to_owned(), MarkValue::On)]);
        inline.push_text("aé", &Marks::new());
        inline.push_text("👋漢", &bold);
        inline.push_atom(Atom::new("wikilink").with("target", "Note"), &bold);
        inline.push_text("z", &Marks::new());

        let total = inline.len();
        for start in 0..=total + 2 {
            for end in 0..=total + 2 {
                let mut expected = Inline::new();
                let mut offset = 0;
                for unit in inline.units() {
                    if offset >= start && offset < end {
                        expected.push_unit(unit);
                    }
                    offset += unit.kind.len();
                }
                assert_eq!(inline.slice(start..end), expected, "mismatch for {start}..{end}");
            }
        }
    }

    #[test]
    fn without_marks_and_append_preserve_canonical_spans() {
        let plain = Inline::plain("hello");
        assert_eq!(plain.without_marks(), plain);

        let mut marked = Inline::new();
        let bold = Marks::from([(mark::STRONG.to_owned(), MarkValue::On)]);
        marked.push_text("ab", &bold);
        marked.push_text("cd", &Marks::new());
        marked.push_atom(Atom::new("math"), &bold);
        marked.push_text("ef", &bold);

        let stripped = marked.without_marks();
        assert_eq!(stripped.spans().len(), 3);
        assert_eq!(stripped.plain_text(), "abcd\u{FFFC}ef");

        let mut combined = Inline::plain("xy");
        combined.append(&Inline::plain("z"));
        assert_eq!(combined.spans().len(), 1);
        assert_eq!(combined.plain_text(), "xyz");
    }
}
