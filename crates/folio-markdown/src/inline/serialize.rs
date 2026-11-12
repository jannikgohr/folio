//! The inline serializer. For every valid content `c`,
//! `parse_inline(&serialize_inline(c)).content == c`.
//!
//! It gets there by checking its output with the parser. It writes Markdown
//! markers first. A mark the parser does not read back at its markers is
//! written as an HTML tag instead, and tags pair up without regard to what
//! stands around them. With every mark as a tag and every special character
//! escaped, nothing is left for the parser to read differently, so there is
//! always a spelling that works.

use std::collections::BTreeMap;
use std::ops::Range;

use folio_model::{Atom, Inline, MarkValue, Marks, Span, is_name, mark};

use super::atom;
use super::parse::{ConstructKind, ParsedInline, parse_inline};

/// The order of marks that open at the same place and cover the same
/// stretch, outermost first. Emphasis sits outside strong because that is
/// how `***a***` parses. Other marks follow by name.
const WRAPS: [&str; 5] = [mark::LINK, mark::EM, mark::STRONG, mark::STRIKE, mark::CODE];

/// Characters that can start or end syntax in running text.
const SPECIAL: &str = "\\`*_~[]!<";

/// Past this many escapes, the serializer keeps them all instead of testing
/// each one.
const MAX_ESCAPE_TRIALS: usize = 256;

/// Past this many marks moved from markers to tags one at a time, the
/// serializer writes every mark as a tag. Both limits bound the work on a
/// block that another replica filled with thousands of marks.
const MAX_FORM_TRIALS: usize = 64;

/// Write inline content as Markdown.
///
/// The result parses back to exactly `content`, provided the content is
/// valid, see [`Inline::is_valid`]. Marks and atoms with invalid names are
/// left out.
pub fn serialize_inline(content: &Inline) -> String {
    let mut plan = plan(content);
    let expected = expected(&plan);

    // Most text needs no escapes, so try without first.
    let bare = render(&plan);
    if parse_inline(&bare.text).content == expected {
        return bare.text;
    }

    for unit in &mut plan {
        unit.escape = matches!(unit.kind, Kind::Char(c) if SPECIAL.contains(c));
    }
    let mut rendered = settle_forms(&mut plan, &expected);

    // With the forms settled, the text may need no escapes after all.
    let escaped: Vec<usize> = (0..plan.len()).filter(|index| plan[*index].escape).collect();
    let mut bare = plan.clone();
    bare.iter_mut().for_each(|unit| unit.escape = false);
    let trial = render(&bare);
    if parse_inline(&trial.text).content == expected {
        return trial.text;
    }

    // Otherwise take back every escape the text parses the same without.
    if escaped.len() <= MAX_ESCAPE_TRIALS {
        // Going backwards leaves the escape on the opening character.
        for index in escaped.into_iter().rev() {
            plan[index].escape = false;
            let trial = render(&plan);
            if parse_inline(&trial.text).content == expected {
                rendered = trial;
            } else {
                plan[index].escape = true;
            }
        }
    }
    rendered.text
}

/// Render the plan with every special character escaped, moving marks from
/// markers to tags until the parser reads the output the way the plan means
/// it.
fn settle_forms(plan: &mut [PlanUnit], expected: &Inline) -> Rendered {
    for _ in 0..MAX_FORM_TRIALS {
        let rendered = render(plan);
        let parsed = parse_inline(&rendered.text);
        if &parsed.content == expected {
            return rendered;
        }
        // Fix one run at a time, outermost first. A marker that fails to
        // parse can throw off the runs inside it, and those may be fine
        // once it is a tag.
        let failed = rendered
            .runs
            .iter()
            .filter(|run| !run.tag && !recognized(run, &parsed))
            .min_by_key(|run| run.open.start);
        let Some(run) = failed else {
            // Every marker was read as written and the content still
            // differs. No case of this is known. The plainest spelling
            // holds regardless.
            break;
        };
        for unit in &mut plan[run.units.clone()] {
            if let Some(mark) = unit.marks.get_mut(&run.name) {
                mark.tag = true;
            }
        }
    }
    plainest(plan);
    let rendered = render(plan);
    debug_assert_eq!(&parse_inline(&rendered.text).content, expected);
    rendered
}

/// Switch the plan to the spelling that cannot be misread: every mark a
/// tag, every atom a span, every special character escaped.
fn plainest(plan: &mut [PlanUnit]) {
    for unit in plan {
        unit.marks.values_mut().for_each(|mark| mark.tag = true);
        match &mut unit.kind {
            Kind::Char(c) => unit.escape = SPECIAL.contains(*c),
            Kind::Atom { native, .. } => *native = false,
        }
    }
}

fn recognized(run: &Run, parsed: &ParsedInline) -> bool {
    parsed.constructs.iter().any(|construct| {
        matches!(&construct.kind, ConstructKind::Mark(name) if *name == run.name)
            && construct.markers == [run.open.clone(), run.close.clone()]
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    Char(char),
    /// `native` says whether to write the atom's own syntax or a span.
    Atom {
        atom: Atom,
        native: bool,
    },
}

/// A mark on a unit and how to write it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PlanMark {
    value: MarkValue,
    /// Write a tag instead of Markdown markers.
    tag: bool,
}

#[derive(Clone, Debug)]
struct PlanUnit {
    kind: Kind,
    marks: BTreeMap<String, PlanMark>,
    /// Whether to put a backslash in front of the character.
    escape: bool,
}

impl PlanUnit {
    /// Whether the unit sits in a code span written with backticks.
    fn in_code_span(&self) -> bool {
        self.marks.get(mark::CODE).is_some_and(|mark| !mark.tag)
    }
}

fn valid_value(value: &MarkValue) -> bool {
    match value {
        MarkValue::On => true,
        MarkValue::Attrs(attrs) => !attrs.is_empty() && attrs.keys().all(|key| is_name(key)),
    }
}

/// The marks of one span and how each starts out: with Markdown markers
/// where the mark has them, as a tag otherwise. `links` remembers which
/// link values survive their Markdown spelling.
fn plan_marks<'a>(
    marks: &'a Marks,
    is_atom: bool,
    links: &mut BTreeMap<&'a MarkValue, bool>,
) -> BTreeMap<String, PlanMark> {
    marks
        .iter()
        .filter(|(name, value)| is_name(name) && valid_value(value))
        .map(|(name, value)| {
            let markers = match (name.as_str(), value) {
                (mark::STRONG | mark::EM | mark::STRIKE, MarkValue::On) => true,
                // Backticks hold characters only.
                (mark::CODE, MarkValue::On) => !is_atom,
                (mark::LINK, MarkValue::Attrs(_)) => {
                    *links.entry(value).or_insert_with(|| link_survives(value))
                }
                _ => false,
            };
            (name.clone(), PlanMark { value: value.clone(), tag: !markers })
        })
        .collect()
}

/// Turn content into units and decide what can be decided up front: which
/// marks and atoms have no Markdown syntax and start out as tags.
fn plan(content: &Inline) -> Vec<PlanUnit> {
    let mut links = BTreeMap::new();
    let mut plan = Vec::new();
    for span in content.spans() {
        match span {
            Span::Text { text, marks } => {
                let marks = plan_marks(marks, false, &mut links);
                plan.extend(text.chars().map(|c| PlanUnit {
                    kind: Kind::Char(c),
                    marks: marks.clone(),
                    escape: false,
                }));
            }
            Span::Atom { atom, marks } => {
                let marks = plan_marks(marks, true, &mut links);
                let kind = if is_name(&atom.kind) && atom.attrs.keys().all(|key| is_name(key)) {
                    Kind::Atom { atom: atom.clone(), native: atom_survives(atom) }
                } else {
                    // An atom no document can hold. Keep its place.
                    Kind::Char('\u{FFFC}')
                };
                plan.push(PlanUnit { kind, marks, escape: false });
            }
        }
    }
    plan
}

/// Whether `[text](destination "title")` reads back as this link value.
fn link_survives(value: &MarkValue) -> bool {
    let mut source = String::from("[x");
    link_tail(value, &mut source);
    let mut expected = Inline::new();
    expected.push_text("x", &Marks::from([(mark::LINK.to_owned(), value.clone())]));
    parse_inline(&source).content == expected
}

/// Whether the atom has syntax of its own that reads back as this atom.
fn atom_survives(atom: &Atom) -> bool {
    let Some(source) = atom_source(atom) else { return false };
    let mut expected = Inline::new();
    expected.push_atom(atom.clone(), &Marks::new());
    parse_inline(&source).content == expected
}

/// The content the plan stands for.
fn expected(plan: &[PlanUnit]) -> Inline {
    let mut inline = Inline::new();
    for unit in plan {
        let marks: Marks = unit.marks.iter().map(|(name, mark)| (name.clone(), mark.value.clone())).collect();
        match &unit.kind {
            Kind::Char(c) => inline.push_char(*c, &marks),
            Kind::Atom { atom, .. } => inline.push_atom(atom.clone(), &marks),
        }
    }
    inline
}

/// A mark the renderer wrote, with the places of its two markers.
struct Run {
    name: String,
    tag: bool,
    open: Range<usize>,
    close: Range<usize>,
    units: Range<usize>,
}

struct Rendered {
    text: String,
    runs: Vec<Run>,
}

struct Open<'a> {
    name: &'a str,
    mark: &'a PlanMark,
    open: Range<usize>,
    start: usize,
}

/// The HTML tag for a mark that has one.
fn tag_name(name: &str, mark: &PlanMark) -> Option<&'static str> {
    match (name, &mark.value) {
        (mark::STRONG, MarkValue::On) => Some("strong"),
        (mark::EM, MarkValue::On) => Some("em"),
        (mark::STRIKE, MarkValue::On) => Some("del"),
        (mark::CODE, MarkValue::On) => Some("code"),
        _ => None,
    }
}

fn open_marker(name: &str, mark: &PlanMark, out: &mut String) {
    if !mark.tag {
        out.push_str(match name {
            mark::STRONG => "**",
            mark::EM => "*",
            mark::STRIKE => "~~",
            _ => "[",
        });
    } else if let Some(tag) = tag_name(name, mark) {
        out.push('<');
        out.push_str(tag);
        out.push('>');
    } else {
        let attrs = match &mark.value {
            MarkValue::On => None,
            MarkValue::Attrs(attrs) => Some(attrs),
        };
        span_open("mark", name, attrs.into_iter().flatten(), out);
    }
}

fn close_marker(name: &str, mark: &PlanMark, out: &mut String) {
    if !mark.tag {
        match name {
            mark::STRONG => out.push_str("**"),
            mark::EM => out.push('*'),
            mark::STRIKE => out.push_str("~~"),
            _ => link_tail(&mark.value, out),
        }
    } else {
        out.push_str("</");
        out.push_str(tag_name(name, mark).unwrap_or("span"));
        out.push('>');
    }
}

fn render(plan: &[PlanUnit]) -> Rendered {
    let mut out = String::new();
    let mut runs = Vec::new();
    let mut stack: Vec<Open<'_>> = Vec::new();

    let close_top = |stack: &mut Vec<Open<'_>>, out: &mut String, runs: &mut Vec<Run>, at: usize| {
        let top = stack.pop().expect("a mark is open");
        let start = out.len();
        close_marker(top.name, top.mark, out);
        runs.push(Run {
            name: top.name.to_owned(),
            tag: top.mark.tag,
            open: top.open,
            close: start..out.len(),
            units: top.start..at,
        });
    };

    let mut index = 0;
    while index < plan.len() {
        let unit = &plan[index];

        // Close the lowest mark that ends here and everything opened inside
        // it. Marks that go on are reopened below.
        let keep =
            stack.iter().position(|open| unit.marks.get(open.name) != Some(open.mark)).unwrap_or(stack.len());
        while stack.len() > keep {
            close_top(&mut stack, &mut out, &mut runs, index);
        }

        // Open what is missing. The mark that reaches furthest goes outside.
        // A code span in backticks is no wrapper, it is written below.
        let mut opening: Vec<(&str, &PlanMark, usize)> = unit
            .marks
            .iter()
            .filter(|(name, mark)| mark.tag || *name != mark::CODE)
            .filter(|(name, _)| !stack.iter().any(|open| open.name == *name))
            .map(|(name, mark)| {
                let reach =
                    plan[index..].iter().take_while(|unit| unit.marks.get(name) == Some(mark)).count();
                (name.as_str(), mark, reach)
            })
            .collect();
        let rank = |name: &str| WRAPS.iter().position(|wrap| *wrap == name).unwrap_or(WRAPS.len());
        opening.sort_by_key(|(name, _, reach)| (std::cmp::Reverse(*reach), rank(name)));
        for (name, mark, _) in opening {
            let start = out.len();
            open_marker(name, mark, &mut out);
            stack.push(Open { name, mark, open: start..out.len(), start: index });
        }

        if unit.in_code_span() {
            let end = index
                + plan[index..]
                    .iter()
                    .take_while(|other| matches!(other.kind, Kind::Char(_)) && other.marks == unit.marks)
                    .count();
            let text: String = plan[index..end]
                .iter()
                .filter_map(|unit| match unit.kind {
                    Kind::Char(c) => Some(c),
                    Kind::Atom { .. } => None,
                })
                .collect();
            let (open, close) = code_span(&text, &mut out);
            runs.push(Run { name: mark::CODE.to_owned(), tag: false, open, close, units: index..end });
            index = end;
            continue;
        }
        match &unit.kind {
            Kind::Char(c) => {
                if unit.escape {
                    out.push('\\');
                }
                out.push(*c);
            }
            Kind::Atom { atom, native } => match atom_source(atom).filter(|_| *native) {
                Some(source) => out.push_str(&source),
                None => {
                    span_open("atom", &atom.kind, &atom.attrs, &mut out);
                    out.push_str("</span>");
                }
            },
        }
        index += 1;
    }
    while !stack.is_empty() {
        close_top(&mut stack, &mut out, &mut runs, plan.len());
    }
    Rendered { text: out, runs }
}

/// Write `<span data-mark="name" data-key="value">`, or the same for an
/// atom.
fn span_open<'a>(
    role: &str,
    name: &str,
    attrs: impl IntoIterator<Item = (&'a String, &'a String)>,
    out: &mut String,
) {
    out.push_str("<span data-");
    out.push_str(role);
    out.push_str("=\"");
    out.push_str(name);
    out.push('"');
    for (key, value) in attrs {
        out.push_str(" data-");
        out.push_str(key);
        out.push_str("=\"");
        for c in value.chars() {
            match c {
                '&' => out.push_str("&amp;"),
                '"' => out.push_str("&quot;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                c if c.is_control() => {
                    out.push_str("&#");
                    out.push_str(&u32::from(c).to_string());
                    out.push(';');
                }
                c => out.push(c),
            }
        }
        out.push('"');
    }
    out.push('>');
}

/// Write a code span and return the ranges of its two markers.
fn code_span(text: &str, out: &mut String) -> (Range<usize>, Range<usize>) {
    // The fence must differ in length from every backtick run inside.
    let mut inner_runs = Vec::new();
    let mut run = 0;
    for c in text.chars().chain([' ']) {
        if c == '`' {
            run += 1;
        } else if run > 0 {
            inner_runs.push(run);
            run = 0;
        }
    }
    let fence = (1..).find(|len| !inner_runs.contains(len)).expect("some length is free");
    // The parser strips one space of padding from each side when both are
    // there. Pad where that keeps the content intact.
    let spaced =
        text.len() >= 2 && text.starts_with(' ') && text.ends_with(' ') && text.bytes().any(|b| b != b' ');
    let pad = if spaced || text.starts_with('`') || text.ends_with('`') { " " } else { "" };

    let start = out.len();
    out.extend(std::iter::repeat_n('`', fence));
    out.push_str(pad);
    let open = start..out.len();
    out.push_str(text);
    let close_start = out.len();
    out.push_str(pad);
    out.extend(std::iter::repeat_n('`', fence));
    (open, close_start..out.len())
}

fn escape(text: &str, special: &str, out: &mut String) {
    for c in text.chars() {
        if special.contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
}

/// Write `](destination "title")` for a link value.
fn link_tail(value: &MarkValue, out: &mut String) {
    let attrs = match value {
        MarkValue::Attrs(attrs) => Some(attrs),
        MarkValue::On => None,
    };
    let get = |key: &str| attrs.and_then(|attrs| attrs.get(key)).map(String::as_str);
    out.push_str("](");
    destination(get("href").unwrap_or(""), out);
    title(get("title"), out);
    out.push(')');
}

fn destination(href: &str, out: &mut String) {
    let mut depth = 0i32;
    let balanced = href.chars().all(|c| {
        depth += match c {
            '(' => 1,
            ')' => -1,
            _ => 0,
        };
        depth >= 0
    }) && depth == 0;
    let bare = !href.is_empty()
        && !href.starts_with('<')
        && balanced
        && !href.chars().any(|c| c.is_whitespace() || c.is_control());
    if bare {
        escape(href, "\\", out);
    } else {
        out.push('<');
        escape(href, "\\<>", out);
        out.push('>');
    }
}

fn title(title: Option<&str>, out: &mut String) {
    if let Some(title) = title {
        out.push_str(" \"");
        escape(title, "\\\"", out);
        out.push('"');
    }
}

/// The atom in its own syntax, for kinds that have one. Whether that reads
/// back as the same atom is for [`atom_survives`] to say.
fn atom_source(atom: &Atom) -> Option<String> {
    let get = |key: &str| atom.attrs.get(key).map(String::as_str);
    let mut out = String::new();
    match atom.kind.as_str() {
        atom::WIKILINK => {
            out.push_str("[[");
            escape(get("target")?, "\\[]|", &mut out);
            if let Some(label) = get("label") {
                out.push('|');
                escape(label, "\\[]", &mut out);
            }
            out.push_str("]]");
        }
        atom::IMAGE => {
            out.push_str("![");
            escape(get("alt").unwrap_or(""), SPECIAL, &mut out);
            out.push_str("](");
            destination(get("src")?, &mut out);
            title(get("title"), &mut out);
            out.push(')');
        }
        _ => return None,
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn arb_value() -> impl Strategy<Value = MarkValue> {
        prop_oneof![
            Just(MarkValue::On),
            prop::collection::btree_map("[a-c]", "[ab<>&\"\\\\ \n]{0,3}", 1..3).prop_map(MarkValue::Attrs),
        ]
    }

    fn arb_content() -> impl Strategy<Value = Inline> {
        let marks = prop::collection::btree_map(
            prop::sample::select(vec!["strong", "em", "strike", "code", "link", "note"]),
            arb_value(),
            0..4,
        );
        let atom = ("(wikilink|image|math)", prop::collection::btree_map("[a-c]", "[ab<\"|\\]]{0,3}", 0..3))
            .prop_map(|(kind, attrs)| Atom { kind, attrs });
        let piece = prop_oneof![
            4 => "[ab *_~`\\[\\]()!<>&\\\\/\n]{1,6}".prop_map(Ok),
            1 => atom.prop_map(Err),
        ];
        prop::collection::vec((piece, marks), 0..6).prop_map(|pieces| {
            let mut inline = Inline::new();
            for (piece, marks) in pieces {
                let marks: Marks = marks.into_iter().map(|(name, value)| (name.to_owned(), value)).collect();
                match piece {
                    Ok(text) => inline.push_text(&text, &marks),
                    Err(atom) => inline.push_atom(atom, &marks),
                }
            }
            inline
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2000))]

        /// The spelling the serializer falls back on reads back exactly,
        /// whatever the content. Everything else rests on this.
        #[test]
        fn the_plainest_spelling_is_exact(content in arb_content()) {
            let mut plan = plan(&content);
            plainest(&mut plan);
            let text = render(&plan).text;
            prop_assert_eq!(parse_inline(&text).content, content, "via {:?}", text);
        }
    }
}
