//! What a block shows: its text with the Markdown markers hidden, and the
//! map between that text and the block's source.
//!
//! The block with the caret is made from its buffer. A construct shows its
//! markers only while the selection touches it. Every other block is made
//! from its content and shows no markers at all.

use std::ops::Range;

use folio_markdown::{ConstructKind, ParsedInline};
use folio_model::{Atom, Inline, Marks, Span, UnitKind, mark};

/// How a stretch of shown text looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Style {
    Bold,
    Italic,
    Strike,
    Mono,
    /// A marker, drawn pale.
    Dim,
    Link,
    /// Text that is still being composed by an input method.
    Composing,
    /// A piece of code the host's highlighter named.
    Code(folio_editor::Token),
}

/// A stretch of the shown text and the source it stands for. The source is
/// the buffer for the block with the caret and the content for the others.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Piece {
    shown: Range<usize>,
    source: Range<usize>,
    /// The shown text is the source, byte for byte. Otherwise it stands in
    /// for it, as a label does for an atom, and has no places inside.
    exact: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub text: String,
    pub styles: Vec<(Range<usize>, Style)>,
    pieces: Vec<Piece>,
}

impl Shown {
    fn push(&mut self, text: &str, source: Range<usize>, exact: bool) {
        let start = self.text.len();
        self.text.push_str(text);
        self.pieces.push(Piece { shown: start..self.text.len(), source, exact });
    }

    /// The source offset of a place in the shown text. Between a piece of
    /// text and a hidden marker the place belongs to the text.
    pub fn to_source(&self, shown: usize) -> usize {
        let touching = |piece: &&Piece| piece.shown.start <= shown && shown <= piece.shown.end;
        if let Some(piece) = self.pieces.iter().filter(|piece| piece.exact).find(touching) {
            return piece.source.start + (shown - piece.shown.start);
        }
        match self.pieces.iter().find(touching) {
            // Inside a stand-in: the nearer end.
            Some(piece) if shown - piece.shown.start < piece.shown.end - shown => piece.source.start,
            Some(piece) => piece.source.end,
            None => self.pieces.last().map_or(0, |piece| piece.source.end),
        }
    }

    /// Where a source offset is in the shown text.
    pub fn to_shown(&self, source: usize) -> usize {
        for piece in &self.pieces {
            if source < piece.source.end || (piece.exact && source == piece.source.end) {
                return match piece.exact {
                    true => piece.shown.start + source.saturating_sub(piece.source.start),
                    false if source <= piece.source.start => piece.shown.start,
                    false => piece.shown.end,
                };
            }
        }
        self.text.len()
    }

    fn style(&mut self, source: Range<usize>, style: Style) {
        let range = self.to_shown(source.start)..self.to_shown(source.end);
        if !range.is_empty() {
            self.styles.push((range, style));
        }
    }

    /// A block without the caret: its content, with atoms as labels. The
    /// source offsets are content offsets.
    pub fn of_content(content: &Inline) -> Shown {
        let mut shown = Shown::default();
        let mut offset = 0;
        for span in content.spans() {
            let start = shown.text.len();
            match span {
                Span::Text { text, .. } => {
                    shown.push(text, offset..offset + text.len(), true);
                    offset += text.len();
                }
                Span::Atom { atom, .. } => {
                    shown.push(&label(atom), offset..offset + 1, false);
                    offset += 1;
                    shown.styles.push((start..shown.text.len(), Style::Link));
                }
            }
            mark_styles(span.marks(), start..shown.text.len(), &mut shown.styles);
        }
        shown
    }

    /// The text of a block that takes no marks, such as code.
    pub fn of_plain(text: &str) -> Shown {
        let mut shown = Shown::default();
        shown.push(text, 0..text.len(), true);
        shown.styles.push((0..text.len(), Style::Mono));
        shown
    }

    /// The block with the caret: its buffer, with the markers of every
    /// construct the selection does not touch hidden. The source offsets
    /// are buffer offsets.
    pub fn of_buffer(text: &str, parsed: &ParsedInline, selection: Range<usize>) -> Shown {
        let units = parsed.content.units();
        let unit_at = |source: &Range<usize>| {
            parsed.map.sources().position(|other| other == source).and_then(|index| units.get(index))
        };

        // What to put in place of which part of the buffer.
        let mut swaps: Vec<(Range<usize>, String)> = Vec::new();
        let mut revealed: Vec<Range<usize>> = Vec::new();
        let mut atoms: Vec<Range<usize>> = Vec::new();
        for construct in &parsed.constructs {
            let range = &construct.range;
            if swaps.iter().any(|(swapped, _)| swapped.start <= range.start && range.end <= swapped.end) {
                // Inside something that is hidden as a whole.
                continue;
            }
            let touched = selection.start <= range.end && range.start <= selection.end;
            match &construct.kind {
                ConstructKind::Atom(_) if touched => atoms.push(range.clone()),
                ConstructKind::Atom(_) => {
                    let text = match unit_at(range).map(|unit| unit.kind) {
                        Some(UnitKind::Atom(atom)) => label(atom),
                        _ => String::new(),
                    };
                    swaps.push((range.clone(), text));
                    atoms.push(range.clone());
                }
                ConstructKind::Entity if !touched => {
                    let text = match unit_at(range).map(|unit| unit.kind) {
                        Some(UnitKind::Char(c)) => c.to_string(),
                        _ => String::new(),
                    };
                    swaps.push((range.clone(), text));
                }
                _ if touched => revealed.extend(construct.markers.iter().cloned()),
                _ => swaps.extend(construct.markers.iter().map(|marker| (marker.clone(), String::new()))),
            }
        }
        swaps.sort_by_key(|(range, _)| range.start);

        let mut shown = Shown::default();
        let mut at = 0;
        for (range, replacement) in &swaps {
            if range.start < at {
                continue;
            }
            shown.push(&text[at..range.start], at..range.start, true);
            shown.push(replacement, range.clone(), false);
            at = range.end;
        }
        shown.push(&text[at..], at..text.len(), true);

        for (unit, source) in units.iter().zip(parsed.map.sources()) {
            let range = shown.to_shown(source.start)..shown.to_shown(source.end);
            mark_styles(unit.marks, range, &mut shown.styles);
        }
        for marker in revealed {
            shown.style(marker, Style::Dim);
        }
        for atom in atoms {
            shown.style(atom, Style::Link);
        }
        shown
    }

    /// Show text that an input method is composing at a source offset. It
    /// is not part of the document yet and maps to that one offset.
    pub fn compose(&mut self, at: usize, preedit: &str) {
        let shown_at = self.to_shown(at);
        let len = preedit.len();
        self.text.insert_str(shown_at, preedit);
        for (range, _) in &mut self.styles {
            if range.start >= shown_at {
                range.start += len;
            }
            if range.end > shown_at {
                range.end += len;
            }
        }
        let mut pieces = Vec::with_capacity(self.pieces.len() + 2);
        let mut placed = false;
        for piece in self.pieces.drain(..) {
            if placed || piece.shown.end < shown_at || (piece.shown.end == shown_at && !piece.exact) {
                let shift = if placed { len } else { 0 };
                pieces.push(Piece { shown: piece.shown.start + shift..piece.shown.end + shift, ..piece });
                continue;
            }
            // Split the piece the text lands in.
            let cut = shown_at - piece.shown.start;
            let source_cut = if piece.exact { piece.source.start + cut } else { piece.source.end };
            pieces.push(Piece {
                shown: piece.shown.start..shown_at,
                source: piece.source.start..source_cut,
                exact: piece.exact,
            });
            pieces.push(Piece {
                shown: shown_at..shown_at + len,
                source: source_cut..source_cut,
                exact: false,
            });
            pieces.push(Piece {
                shown: shown_at + len..piece.shown.end + len,
                source: source_cut..piece.source.end,
                exact: piece.exact,
            });
            placed = true;
        }
        if !placed {
            let end = pieces.last().map_or(0, |piece: &Piece| piece.source.end);
            pieces.push(Piece { shown: shown_at..shown_at + len, source: end..end, exact: false });
        }
        self.pieces = pieces;
        self.styles.push((shown_at..shown_at + len, Style::Composing));
    }
}

/// What an atom shows while its source is hidden.
fn label(atom: &Atom) -> String {
    if let (folio_markdown::atom::MENTION, Some(user)) = (atom.kind.as_str(), atom.attrs.get("user")) {
        return format!("@{user}");
    }
    ["label", "target", "alt", "src", "source"]
        .iter()
        .find_map(|key| atom.attrs.get(*key))
        .map_or(atom.kind.as_str(), String::as_str)
        .to_owned()
}

fn mark_styles(marks: &Marks, range: Range<usize>, styles: &mut Vec<(Range<usize>, Style)>) {
    if range.is_empty() {
        return;
    }
    for name in marks.keys() {
        let style = match name.as_str() {
            mark::STRONG => Style::Bold,
            mark::EM => Style::Italic,
            mark::STRIKE => Style::Strike,
            mark::CODE => Style::Mono,
            mark::LINK => Style::Link,
            _ => continue,
        };
        styles.push((range.clone(), style));
    }
}

#[cfg(test)]
mod tests {
    use folio_markdown::parse_inline;

    use super::*;

    fn buffer(text: &str, selection: Range<usize>) -> Shown {
        Shown::of_buffer(text, &parse_inline(text), selection)
    }

    #[test]
    fn markers_show_only_where_the_selection_touches() {
        let text = "a **b** [[N|label]] \\* &amp; `c`";
        // The caret in `a`: nothing is revealed.
        assert_eq!(buffer(text, 0..0).text, "a b label * & c");
        // The caret next to `b` reveals the bold markers only.
        assert_eq!(buffer(text, 5..5).text, "a **b** label * & c");
        assert_eq!(buffer(text, 2..2).text, "a **b** label * & c");
        // In the wikilink: its source.
        assert_eq!(buffer(text, 10..10).text, "a b [[N|label]] * & c");
        // A selection over everything reveals everything.
        assert_eq!(buffer(text, 0..text.len()).text, text);
    }

    #[test]
    fn places_map_both_ways() {
        let text = "a **b** c";
        let shown = buffer(text, 0..0);
        assert_eq!(shown.text, "a b c");
        // In front of `b` is behind the opening marker, and behind `b` is in
        // front of the closing one: a click next to bold text lands inside.
        assert_eq!(shown.to_source(2), 2);
        assert_eq!(shown.to_source(3), 5);
        assert_eq!(shown.to_source(4), 8);
        for (source, place) in [(0, 0), (2, 2), (3, 2), (4, 2), (5, 3), (6, 3), (7, 3), (8, 4), (9, 5)] {
            assert_eq!(shown.to_shown(source), place, "source {source}");
        }
        assert_eq!(shown.styles, [(2..3, Style::Bold)]);

        let atom = buffer("x [[N]] y", 0..0);
        assert_eq!(atom.text, "x N y");
        assert_eq!((atom.to_source(2), atom.to_source(3)), (2, 7));
        assert_eq!((atom.to_shown(2), atom.to_shown(4), atom.to_shown(7)), (2, 3, 3));
    }

    #[test]
    fn content_shows_without_markers() {
        let shown = Shown::of_content(&parse_inline("a **b** [[N]] c").content);
        assert_eq!(shown.text, "a b N c");
        assert_eq!(shown.styles, [(2..3, Style::Bold), (4..5, Style::Link)]);
        // The atom is one unit of content.
        assert_eq!((shown.to_source(4), shown.to_source(5), shown.to_source(7)), (4, 5, 7));
        assert_eq!((shown.to_shown(4), shown.to_shown(5)), (4, 5));
    }

    #[test]
    fn composed_text_stands_at_one_place() {
        let mut shown = buffer("a **b** c", 0..0);
        shown.compose(5, "xy");
        assert_eq!(shown.text, "a bxy c");
        assert_eq!(shown.to_shown(5), 3);
        assert_eq!(shown.to_source(4), 5);
        assert_eq!(shown.to_shown(8), 6);
        assert!(shown.styles.contains(&(3..5, Style::Composing)));
    }
}
