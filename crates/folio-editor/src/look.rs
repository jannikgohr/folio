//! What the Markdown of a block looks like on the screen: which markers
//! hide, which show pale, what stands in for an atom and which marks style
//! the text. A view applies this to the text it shows. Both views read it
//! from here, so they cannot disagree on what is hidden.

use std::collections::BTreeMap;
use std::ops::Range;

use folio_markdown::{ConstructKind, ParsedInline, atom};
use folio_model::{Atom, MarkValue, UnitKind};

/// How a stretch of a block's Markdown looks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Look {
    /// Not shown: a marker away from the selection.
    Hidden,
    /// Shown as other text: an atom away from the selection by its label,
    /// a character reference by its character.
    Replaced(String),
    /// A marker the selection touches, shown pale.
    Marker,
    /// A construct the selection touches, by its mark's name, over its
    /// markers and its text, so a view can draw the markers as part of
    /// it, such as the backticks of code.
    Span(String),
    /// Text that carries a mark, by the mark's name, with its attributes,
    /// such as a link's `href`.
    Mark(String, BTreeMap<String, String>),
    /// The source of an atom, or its label, with the atom.
    Atom(Atom),
    /// A callout's marker, shown as the icon of its type, by the icon's
    /// Lucide name.
    Icon(String),
    /// A callout's title.
    Title,
    /// What stands at an empty range behind a callout's marker when the
    /// callout has no title: the title its type gives it.
    DefaultTitle(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoration {
    pub range: Range<usize>,
    pub look: Look,
}

/// Binary-search `sources` (sorted by `start`) for the first entry equal to `range`.
fn find_source(sources: &[&Range<usize>], range: &Range<usize>) -> Option<usize> {
    let mut index = sources.partition_point(|source| source.start < range.start);
    while let Some(&source) = sources.get(index) {
        if source.start > range.start {
            break;
        }
        if source == range {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// How the Markdown of a block looks. `selection` is the selection in the
/// text when the block has it: the markers of every construct it touches
/// show. Without one every marker hides.
pub fn decorate(parsed: &ParsedInline, selection: Option<Range<usize>>) -> Vec<Decoration> {
    let units = parsed.content.units();
    let mut sources: Option<Vec<&Range<usize>>> = None;
    let mut source_index = |range: &Range<usize>| {
        let sources = sources.get_or_insert_with(|| parsed.map.sources().collect());
        debug_assert!(sources.windows(2).all(|pair| pair[0].start <= pair[1].start));
        find_source(sources, range)
    };

    let mut out = Vec::new();
    // Ranges hidden as a whole, whose inner constructs need no looks.
    let mut whole: Vec<Range<usize>> = Vec::new();
    for construct in &parsed.constructs {
        let range = &construct.range;
        if whole.iter().any(|outer| outer.start <= range.start && range.end <= outer.end) {
            continue;
        }
        let touched = selection
            .as_ref()
            .is_some_and(|selection| selection.start <= range.end && range.start <= selection.end);
        match &construct.kind {
            ConstructKind::Atom(kind) => {
                let atom = source_index(range)
                    .and_then(|index| match &units.get(index)?.kind {
                        UnitKind::Atom(atom) => Some(*atom),
                        UnitKind::Char(_) => None,
                    })
                    .cloned()
                    .unwrap_or_else(|| Atom::new(kind.clone()));
                if !touched {
                    out.push(Decoration { range: range.clone(), look: Look::Replaced(label(&atom)) });
                    whole.push(range.clone());
                }
                out.push(Decoration { range: range.clone(), look: Look::Atom(atom) });
            }
            ConstructKind::Entity if !touched => {
                let shown = source_index(range)
                    .and_then(|index| match units.get(index)?.kind {
                        UnitKind::Char(c) => Some(c),
                        UnitKind::Atom(_) => None,
                    })
                    .map(String::from)
                    .unwrap_or_default();
                out.push(Decoration { range: range.clone(), look: Look::Replaced(shown) });
                whole.push(range.clone());
            }
            _ => {
                if let (true, ConstructKind::Mark(name)) = (touched, &construct.kind) {
                    out.push(Decoration { range: range.clone(), look: Look::Span(name.clone()) });
                }
                let look = if touched { Look::Marker } else { Look::Hidden };
                out.extend(
                    construct
                        .markers
                        .iter()
                        .map(|marker| Decoration { range: marker.clone(), look: look.clone() }),
                );
            }
        }
    }
    // A mark over touching units is one stretch, so a view draws its
    // background and corners once, not around every character. Two links
    // side by side stay two.
    let mark = |name: &str, value: &MarkValue, range| {
        let attrs = match value {
            MarkValue::Attrs(attrs) => attrs.clone(),
            MarkValue::On => BTreeMap::new(),
        };
        Decoration { range, look: Look::Mark(name.to_owned(), attrs) }
    };
    let mut runs: BTreeMap<&str, (Range<usize>, &MarkValue)> = BTreeMap::new();
    for (unit, source) in units.iter().zip(parsed.map.sources()) {
        if source.is_empty()
            || whole.iter().any(|outer| outer.start <= source.start && source.end <= outer.end)
        {
            continue;
        }
        for (name, value) in unit.marks.iter() {
            match runs.get_mut(name.as_str()) {
                Some((run, held)) if run.end == source.start && *held == value => run.end = source.end,
                _ => {
                    if let Some((run, held)) = runs.insert(name, (source.clone(), value)) {
                        out.push(mark(name, held, run));
                    }
                }
            }
        }
    }
    out.extend(runs.into_iter().map(|(name, (range, value))| mark(name, value, range)));
    out.sort_by_key(|decoration| (decoration.range.start, decoration.range.end));
    out
}

/// What an atom shows while its source is hidden.
pub(crate) fn label(atom: &Atom) -> String {
    if let (atom::MENTION, Some(user)) = (atom.kind.as_str(), atom.attrs.get("user")) {
        return format!("@{user}");
    }
    ["label", "target", "alt", "src", "source"]
        .iter()
        .find_map(|key| atom.attrs.get(*key))
        .map_or(atom.kind.as_str(), String::as_str)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use folio_markdown::parse_inline;
    use folio_model::mark;

    use super::*;

    fn looks(text: &str, selection: Option<Range<usize>>) -> Vec<(&str, Look)> {
        decorate(&parse_inline(text), selection)
            .into_iter()
            .map(|decoration| (&text[decoration.range], decoration.look))
            .collect()
    }

    #[test]
    fn markers_hide_away_from_the_selection_and_show_pale_at_it() {
        let away = looks("a **bc** c", None);
        assert_eq!(
            away,
            [
                ("**", Look::Hidden),
                ("bc", Look::Mark(mark::STRONG.to_owned(), BTreeMap::new())),
                ("**", Look::Hidden)
            ]
        );
        let at = looks("a **bc** c", Some(4..4));
        assert_eq!(
            at,
            [
                ("**", Look::Marker),
                ("**bc**", Look::Span(mark::STRONG.to_owned())),
                ("bc", Look::Mark(mark::STRONG.to_owned(), BTreeMap::new())),
                ("**", Look::Marker)
            ]
        );
    }

    fn note() -> Look {
        Look::Atom(Atom::new(atom::WIKILINK).with("target", "Note").with("label", "a note"))
    }

    #[test]
    fn an_atom_shows_its_label_until_the_selection_reaches_it() {
        let text = "see [[Note|a note]]";
        assert_eq!(
            looks(text, None),
            [("[[Note|a note]]", Look::Replaced("a note".to_owned())), ("[[Note|a note]]", note())]
        );
        assert_eq!(looks(text, Some(text.len()..text.len())), [("[[Note|a note]]", note())]);
    }

    #[test]
    fn a_link_carries_its_address_and_ends_where_the_next_one_starts() {
        let link = |href: &str| {
            Look::Mark(mark::LINK.to_owned(), BTreeMap::from([("href".to_owned(), href.to_owned())]))
        };
        let marks: Vec<_> = looks("[a](x)[b](y)", None)
            .into_iter()
            .filter(|(_, look)| matches!(look, Look::Mark(..)))
            .collect();
        assert_eq!(marks, [("a", link("x")), ("b", link("y"))]);
    }

    #[test]
    fn multiple_atoms_and_entities_resolve_their_own_units() {
        let text = "a &amp; [[One|1]] &lt; [[Two|2]] &gt; **[[Three]]**";
        let away = looks(text, None);
        let replaced: Vec<_> = away
            .iter()
            .filter_map(|(slice, look)| match look {
                Look::Replaced(shown) => Some((*slice, shown.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(
            replaced,
            [
                ("&amp;", "&"),
                ("[[One|1]]", "1"),
                ("&lt;", "<"),
                ("[[Two|2]]", "2"),
                ("&gt;", ">"),
                ("[[Three]]", "Three"),
            ]
        );
        // Touching the second wikilink reveals its source while other atoms and entities stay replaced.
        let two_pos = text.find("[[Two|2]]").unwrap();
        let touched = looks(text, Some(two_pos + 2..two_pos + 2));
        let replaced_touched: Vec<_> = touched
            .iter()
            .filter_map(|(slice, look)| match look {
                Look::Replaced(shown) => Some((*slice, shown.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(
            replaced_touched,
            [("&amp;", "&"), ("[[One|1]]", "1"), ("&lt;", "<"), ("&gt;", ">"), ("[[Three]]", "Three")]
        );
    }
}
