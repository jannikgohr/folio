//! The inline serializer. For every valid content `c`,
//! `parse_inline(&serialize_inline(c)).content == c`.
//!
//! It gets there by checking its output with the parser. It writes Markdown
//! markers first. A mark the parser does not read back at its markers is
//! written as an HTML tag instead, and tags pair up without regard to what
//! stands around them. With every mark as a tag and every special character
//! escaped, nothing is left for the parser to read differently, so there is
//! always a spelling that works.
//!
//! Text that goes into a file has to survive the block parser as well. A
//! [`Shape`] says where the text will stand and whether a spelling fits
//! there. The serializer treats that as a second check and escapes what
//! would otherwise start a block.

use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;

use folio_model::{Atom, Inline, MarkValue, Marks, Span, is_name, mark};

use super::atom;
use super::entity::entity;
use super::parse::{
    Construct, ConstructKind, LinkRefs, autolink, parse_content, parse_gfm_tildes_content,
    parse_with_constructs,
};
use super::syntax::Syntax;

/// The order of marks that open at the same place and cover the same
/// stretch, outermost first. Emphasis sits outside strong because that is
/// how `***a***` parses. Other marks follow by name.
const WRAPS: [&str; 5] = [mark::LINK, mark::EM, mark::STRONG, mark::STRIKE, mark::CODE];

/// Characters that can start a block at the start of a line.
const LINE_START: &str = "#>+-=|:$";

/// How many times the serializer may parse a text to find the escapes it
/// can take back, and how many bytes all those parses may read together.
/// Past either, the escapes not yet looked at stay.
const MAX_ESCAPE_TRIALS: usize = 256;
const TRIAL_BYTES: usize = 400_000;

/// Past this many marks moved from markers to tags one at a time, the
/// serializer writes every mark as a tag. Both limits bound the work on a
/// block that another replica filled with thousands of marks.
const MAX_FORM_TRIALS: usize = 64;

/// Where the text of a block stands in a file.
pub(crate) struct Shape<'a> {
    /// Whether the block parser reads this text back unchanged from the
    /// place the block writer puts it.
    pub fits: &'a dyn Fn(&str) -> bool,
    /// The place holds one line, so every line break is written as a
    /// character reference.
    pub single_line: bool,
}

/// Write inline content as Markdown.
///
/// The result parses back to exactly `content`, provided the content is
/// valid, see [`Inline::is_valid`]. Marks and atoms with invalid names are
/// left out.
pub fn serialize_inline(content: &Inline) -> String {
    serialize(content, None, Syntax::standard_ref())
}

impl Syntax {
    /// Write inline content as Markdown that this syntax parses back to
    /// exactly `content`, see [`serialize_inline`].
    pub fn serialize_inline(&self, content: &Inline) -> String {
        serialize(content, None, self)
    }

    /// Write a heading as [`Syntax::parse_heading`] reads it. A level
    /// outside one to six is written as the nearest one.
    pub fn serialize_heading(&self, level: u8, content: &Inline) -> String {
        format!("{} {}", "#".repeat(level.clamp(1, 6).into()), self.serialize_inline(content))
    }
}

fn parse_inline_content(text: &str, syntax: &Syntax) -> Inline {
    parse_content(text, &LinkRefs::default(), syntax)
}

/// Write the inline content of a block in a file. The result parses back to
/// `content` and fits the shape.
pub(crate) fn serialize_text(content: &Inline, shape: &Shape<'_>, syntax: &Syntax) -> String {
    serialize(content, Some(shape), syntax)
}

/// Whether a single unmarked plain-text string with no inline special
/// characters is guaranteed to survive the block parser unchanged without
/// needing escaping, entity encoding, or a round-trip check.
fn is_plain_block_safe(text: &str, single_line: bool) -> bool {
    if text.is_empty() {
        return false;
    }
    if text.bytes().any(|b| {
        b == b'|' || (single_line && (b == b'\n' || b == b'#')) || (b < 0x20 && b != b'\n') || b == 0x7f
    }) {
        return false;
    }
    if !text.is_ascii() && text.chars().any(char::is_control) {
        return false;
    }
    for line in text.split('\n') {
        if line.is_empty() {
            return false;
        }
        let bytes = line.as_bytes();
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if first == b' ' || last == b' ' {
            return false;
        }
        if (first >= 0x80 && line.starts_with(char::is_whitespace))
            || (last >= 0x80 && line.ends_with(char::is_whitespace))
        {
            return false;
        }
        if LINE_START.as_bytes().contains(&first) {
            return false;
        }
        if first.is_ascii_digit() {
            let after_digits = line.trim_start_matches(|c: char| c.is_ascii_digit());
            if after_digits.starts_with(['.', ')']) {
                return false;
            }
        }
    }
    true
}

fn serialize(content: &Inline, shape: Option<&Shape<'_>>, syntax: &Syntax) -> String {
    if content.is_empty() && shape.is_none() {
        return String::new();
    }
    if let [Span::Text { text, marks }] = content.spans()
        && marks.is_empty()
        && !syntax.has_special(text)
        && shape.is_none_or(|shape| is_plain_block_safe(text, shape.single_line))
    {
        return text.clone();
    }
    let mut plan = plan(content, syntax);
    if let Some(shape) = shape {
        block_forms(&mut plan, shape);
    }
    autolinks(&mut plan);
    let expected_owned;
    let expected: &Inline = if content.is_valid() {
        content
    } else {
        expected_owned = expected(&plan);
        &expected_owned
    };
    let reads_back = |text: &str| {
        if let Some(shape) = shape {
            if text.contains('~') || text.contains('[') {
                let (parsed_content, constructs) = parse_with_constructs(text, syntax);
                parsed_content == *expected
                    && (shape.fits)(text)
                    && other_apps_agree(text, &parsed_content, &constructs, syntax)
            } else {
                parse_inline_content(text, syntax) == *expected && (shape.fits)(text)
            }
        } else {
            parse_inline_content(text, syntax) == *expected
        }
    };

    // Most text needs no escapes, so try without first.
    let bare = render(&plan, syntax);
    if reads_back(&bare.text) {
        return bare.text;
    }

    escape_all(&mut plan, shape, syntax);
    let mut rendered = settle_forms(&mut plan, expected, shape, syntax);

    // With the forms settled, the text may need no escapes after all.
    let escaped: Vec<usize> = (0..plan.len()).filter(|index| plan[*index].escape).collect();
    let mut bare = plan.clone();
    bare.iter_mut().for_each(|unit| unit.escape = false);
    let trial = render(&bare, syntax);
    if reads_back(&trial.text) {
        return trial.text;
    }

    // Otherwise take back every escape the text parses the same without.
    // Each trial parses the whole text, so a long text gets fewer of them.
    // Tildes are taken back apart from the rest, since other apps pair them
    // by rules of their own.
    let mut trials = (TRIAL_BYTES / rendered.text.len().max(1)).clamp(16, MAX_ESCAPE_TRIALS);
    let (tildes, others): (Vec<usize>, Vec<usize>) =
        escaped.into_iter().partition(|index| is_char(&plan[*index], '~'));
    for group in [others, tildes] {
        clear_escapes(&mut plan, &group, &reads_back, &mut rendered, &mut trials, syntax);
    }
    rendered.text
}

/// Whether other apps strike and link only what Folio does in text that
/// goes into a file, and pulldown-cmark strikes what Folio strikes with
/// tildes. Folio reads a single `~` as text, and GFM apps pair them by
/// rules that differ from each other: cmark-gfm's and pulldown-cmark's are
/// both asked. CommonMark forms a link around an autolink, which Folio
/// does not.
fn other_apps_agree(text: &str, content: &Inline, constructs: &[Construct], syntax: &Syntax) -> bool {
    use pulldown_cmark::{Event, Options, Parser, Tag};

    let tildes = text.contains('~');
    if !tildes && !text.contains('[') {
        return true;
    }
    let folio = |name: &str| -> Vec<&Range<usize>> {
        let kind = ConstructKind::Mark(name.to_owned());
        constructs.iter().filter(|c| c.kind == kind).map(|c| &c.range).collect()
    };
    let (strikes, links) = (folio(mark::STRIKE), folio(mark::LINK));
    let mut struck = Vec::new();
    let pulldown =
        Parser::new_ext(text, Options::ENABLE_STRIKETHROUGH).into_offset_iter().all(|(event, range)| {
            match event {
                Event::Start(Tag::Strikethrough) => {
                    struck.push(range.clone());
                    strikes.contains(&&range)
                }
                Event::Start(Tag::Link { .. }) => links.contains(&&range),
                _ => true,
            }
        });
    let kept = strikes.iter().all(|range| !text[(*range).clone()].starts_with('~') || struck.contains(range));
    pulldown && kept && (!tildes || parse_gfm_tildes_content(text, syntax) == *content)
}

/// Take back the escapes at `indexes` where the text still reads back
/// without them. A stretch of escapes is tried as a whole first and only
/// split in two when that fails, so text that needs few escapes costs few
/// trials however many it started with. The back half goes first, which
/// leaves an escape on the opening character of a pair. When the trials
/// run out, the escapes not yet looked at stay.
fn clear_escapes(
    plan: &mut [PlanUnit],
    indexes: &[usize],
    reads_back: &impl Fn(&str) -> bool,
    rendered: &mut Rendered,
    trials: &mut usize,
    syntax: &Syntax,
) {
    if *trials == 0 || indexes.is_empty() {
        return;
    }
    *trials -= 1;
    indexes.iter().for_each(|index| plan[*index].escape = false);
    let trial = render(plan, syntax);
    if reads_back(&trial.text) {
        *rendered = trial;
        return;
    }
    indexes.iter().for_each(|index| plan[*index].escape = true);
    if indexes.len() > 1 {
        let (front, back) = indexes.split_at(indexes.len() / 2);
        clear_escapes(plan, back, reads_back, rendered, trials, syntax);
        clear_escapes(plan, front, reads_back, rendered, trials, syntax);
    }
}

/// Render the plan with every special character escaped, moving marks from
/// markers to tags until the parser reads the output the way the plan means
/// it.
fn settle_forms(
    plan: &mut [PlanUnit],
    expected: &Inline,
    shape: Option<&Shape<'_>>,
    syntax: &Syntax,
) -> Rendered {
    let fits = |text: &str| shape.is_none_or(|shape| (shape.fits)(text));
    for _ in 0..MAX_FORM_TRIALS {
        let rendered = render(plan, syntax);
        let (parsed_content, constructs) = parse_with_constructs(&rendered.text, syntax);
        if &parsed_content == expected {
            if fits(&rendered.text) {
                return rendered;
            }
            // The inline syntax is right and the block parser still reads
            // something else. A line inside backticks may start a block,
            // and nothing can be escaped there, so such code becomes a tag
            // first.
            if code_to_tags(plan, |run| run.iter().any(|unit| is_char(unit, '\n'))) {
                continue;
            }
            break;
        }
        // Fix one run at a time, outermost first. A marker that fails to
        // parse can throw off the runs inside it, and those may be fine
        // once it is a tag.
        let failed = rendered
            .runs
            .iter()
            .filter(|run| !run.tag && !recognized(run, &constructs))
            .min_by_key(|run| run.open.start);
        if let Some(run) = failed {
            for unit in &mut plan[run.units.clone()] {
                if unit.marks.get(&run.name).is_some_and(|mark| !mark.tag || mark.auto) {
                    let mark = Rc::make_mut(&mut unit.marks).get_mut(&run.name).expect("mark checked above");
                    mark.tag = true;
                    mark.auto = false;
                }
            }
            continue;
        }
        // An atom in its own syntax can pair up with its surroundings, the
        // way a stray `<em>` meets a later `</em>`.
        let misread = rendered.atoms.iter().find(|(_, range)| {
            !constructs.iter().any(|construct| {
                matches!(construct.kind, ConstructKind::Atom(_)) && construct.range == *range
            })
        });
        let Some((index, _)) = misread else {
            // Everything was read as written and the content still
            // differs. No case of this is known. The plainest spelling
            // holds regardless.
            break;
        };
        if let Kind::Atom { native, .. } = &mut plan[*index].kind {
            *native = false;
        }
    }
    plainest(plan, shape, syntax);
    let rendered = render(plan, syntax);
    debug_assert_eq!(&parse_inline_content(&rendered.text, syntax), expected);
    debug_assert!(fits(&rendered.text), "the plainest spelling fits: {:?}", rendered.text);
    rendered
}

/// Switch the plan to the spelling that cannot be misread: every mark a
/// tag, every atom a span, every special character escaped.
fn plainest(plan: &mut [PlanUnit], shape: Option<&Shape<'_>>, syntax: &Syntax) {
    for unit in plan.iter_mut() {
        if unit.marks.values().any(|mark| !mark.tag || mark.auto) {
            for mark in Rc::make_mut(&mut unit.marks).values_mut() {
                mark.tag = true;
                mark.auto = false;
            }
        }
        if let Kind::Atom { native, .. } = &mut unit.kind {
            *native = false;
        }
    }
    escape_all(plan, shape, syntax);
}

fn is_char(unit: &PlanUnit, c: char) -> bool {
    matches!(unit.kind, Kind::Char(other) if other == c)
}

/// Escape every character that could be read as syntax. In a file that
/// includes what starts a block at the start of a line.
fn escape_all(plan: &mut [PlanUnit], shape: Option<&Shape<'_>>, syntax: &Syntax) {
    let mut line_start = true;
    // Whether only digits stand between the start of the line and here.
    let mut number = false;
    for unit in plan.iter_mut() {
        let Kind::Char(c) = unit.kind else {
            (line_start, number) = (false, false);
            continue;
        };
        let starts_block = shape.is_some_and(|shape| {
            (line_start && LINE_START.contains(c))
                || (number && matches!(c, '.' | ')'))
                || (shape.single_line && c == '#')
        });
        unit.escape = syntax.is_special_char(c) || starts_block;
        number = (line_start || number) && c.is_ascii_digit();
        line_start = c == '\n';
    }
}

/// Decide what a file forces: which characters are written as character
/// references, and which code spans cannot use backticks.
fn block_forms(plan: &mut [PlanUnit], shape: &Shape<'_>) {
    let blank = |c: char| matches!(c, ' ' | '\t' | '\x0b' | '\x0c');
    let last = plan.len().saturating_sub(1);
    // Whether the line has anything on it yet but blanks.
    let mut content = false;
    for index in 0..plan.len() {
        let Kind::Char(c) = plan[index].kind else {
            content = true;
            continue;
        };
        let line_start = index == 0 || is_char(&plan[index - 1], '\n');
        plan[index].entity = match c {
            // The block parser drops blanks at both ends of a line and
            // reads a line without content as the end of the block.
            '\n' => shape.single_line || !content || index == last,
            '\r' => true,
            c if blank(c) => line_start || index == last,
            _ => false,
        };
        content = c != '\n' && (content || !blank(c));
    }

    // Backticks take no character references.
    code_to_tags(plan, |run| run.iter().any(|unit| unit.entity));
}

/// Switch the code spans that `needs_tag` picks from backticks to tags.
/// Returns whether any changed.
fn code_to_tags(plan: &mut [PlanUnit], needs_tag: impl Fn(&[PlanUnit]) -> bool) -> bool {
    let mut changed = false;
    let mut index = 0;
    while index < plan.len() {
        let end = index + plan[index..].iter().take_while(|unit| unit.in_code_span()).count();
        if end > index && needs_tag(&plan[index..end]) {
            for unit in &mut plan[index..end] {
                Rc::make_mut(&mut unit.marks).get_mut(mark::CODE).expect("the unit is in a code span").tag =
                    true;
            }
            changed = true;
        }
        index = end.max(index + 1);
    }
    changed
}

/// Find links that can be written as `<https://example.com>`: the text is
/// the destination and nothing else changes along it.
fn autolinks(plan: &mut [PlanUnit]) {
    let link =
        |unit: &PlanUnit| unit.marks.get(mark::LINK).filter(|mark| !mark.tag).map(|mark| mark.value.clone());
    let mut index = 0;
    while index < plan.len() {
        let Some(value) = link(&plan[index]) else {
            index += 1;
            continue;
        };
        let end = index + plan[index..].iter().take_while(|unit| link(unit).as_ref() == Some(&value)).count();
        let uniform = plan[index..end].iter().all(|unit| {
            matches!(unit.kind, Kind::Char(_))
                && (Rc::ptr_eq(&unit.marks, &plan[index].marks) || unit.marks == plan[index].marks)
                && !unit.in_code_span()
        });
        let text: String = plan[index..end]
            .iter()
            .filter_map(|unit| match unit.kind {
                Kind::Char(c) => Some(c),
                Kind::Atom { .. } => None,
            })
            .collect();
        let source = format!("<{text}>");
        let href = autolink(&source)
            .filter(|(_, len)| *len == source.len())
            .map(|(href, _)| MarkValue::Attrs(BTreeMap::from([("href".to_owned(), href)])));
        if uniform && href.as_ref() == Some(&value) {
            let mut updated = (*plan[index].marks).clone();
            updated.get_mut(mark::LINK).expect("the unit is in the link").auto = true;
            let updated = Rc::new(updated);
            for unit in &mut plan[index..end] {
                unit.marks = Rc::clone(&updated);
            }
        }
        index = end;
    }
}

fn recognized(run: &Run, constructs: &[Construct]) -> bool {
    constructs.iter().any(|construct| {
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
    /// Write the link as `<destination>`.
    auto: bool,
}

#[derive(Clone, Debug)]
struct PlanUnit {
    kind: Kind,
    marks: Rc<BTreeMap<String, PlanMark>>,
    /// Whether to put a backslash in front of the character.
    escape: bool,
    /// Whether to write the character as a reference such as `&#32;`.
    entity: bool,
}

impl PlanUnit {
    fn new(kind: Kind, marks: Rc<BTreeMap<String, PlanMark>>) -> Self {
        PlanUnit { kind, marks, escape: false, entity: false }
    }

    fn in_autolink(&self) -> bool {
        self.marks.get(mark::LINK).is_some_and(|mark| mark.auto)
    }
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
    syntax: &Syntax,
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
                    *links.entry(value).or_insert_with(|| link_survives(value, syntax))
                }
                _ => false,
            };
            (name.clone(), PlanMark { value: value.clone(), tag: !markers, auto: false })
        })
        .collect()
}

/// Turn content into units and decide what can be decided up front: which
/// marks and atoms have no Markdown syntax and start out as tags.
fn plan(content: &Inline, syntax: &Syntax) -> Vec<PlanUnit> {
    let mut links = BTreeMap::new();
    let empty = Rc::new(BTreeMap::new());
    let mut plan = Vec::with_capacity(content.len() as usize);
    for span in content.spans() {
        match span {
            Span::Text { text, marks } => {
                let marks = if marks.is_empty() {
                    Rc::clone(&empty)
                } else {
                    Rc::new(plan_marks(marks, false, &mut links, syntax))
                };
                plan.extend(text.chars().map(|c| PlanUnit::new(Kind::Char(c), Rc::clone(&marks))));
            }
            Span::Atom { atom, marks } => {
                let marks = if marks.is_empty() {
                    Rc::clone(&empty)
                } else {
                    Rc::new(plan_marks(marks, true, &mut links, syntax))
                };
                let kind = if is_name(&atom.kind) && atom.attrs.keys().all(|key| is_name(key)) {
                    Kind::Atom { atom: atom.clone(), native: atom_survives(atom, syntax) }
                } else {
                    // An atom no document can hold. Keep its place.
                    Kind::Char('\u{FFFC}')
                };
                plan.push(PlanUnit::new(kind, marks));
            }
        }
    }
    plan
}

/// Whether `[text](destination "title")` reads back as this link value.
fn link_survives(value: &MarkValue, syntax: &Syntax) -> bool {
    let mut source = String::from("[x");
    link_tail(value, &mut source);
    let mut expected = Inline::new();
    expected.push_text("x", &Marks::from([(mark::LINK.to_owned(), value.clone())]));
    parse_inline_content(&source, syntax) == expected
}

/// Whether the atom has syntax of its own that reads back as this atom.
fn atom_survives(atom: &Atom, syntax: &Syntax) -> bool {
    let Some(source) = atom_source(atom, syntax) else { return false };
    let mut expected = Inline::new();
    expected.push_atom(atom.clone(), &Marks::new());
    parse_inline_content(&source, syntax) == expected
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
    /// The atoms written in their own syntax, by unit index.
    atoms: Vec<(usize, Range<usize>)>,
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
    if mark.auto {
        out.push('<');
    } else if !mark.tag {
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
    if mark.auto {
        out.push('>');
    } else if !mark.tag {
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

fn render(plan: &[PlanUnit], syntax: &Syntax) -> Rendered {
    let mut out = String::with_capacity(plan.len());
    let mut runs = Vec::new();
    let mut atoms = Vec::new();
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
        // Nothing may stand between the angle brackets of an autolink but
        // its text, so it goes innermost.
        let rank = |name: &str, mark: &PlanMark| match mark.auto {
            true => WRAPS.len() + 1,
            false => WRAPS.iter().position(|wrap| *wrap == name).unwrap_or(WRAPS.len()),
        };
        opening.sort_by_key(|(name, mark, reach)| (std::cmp::Reverse(*reach), rank(name, mark)));
        for (name, mark, _) in opening {
            let start = out.len();
            open_marker(name, mark, &mut out);
            stack.push(Open { name, mark, open: start..out.len(), start: index });
        }

        if unit.in_code_span() {
            let end = index
                + plan[index..]
                    .iter()
                    .take_while(|other| {
                        matches!(other.kind, Kind::Char(_))
                            && (Rc::ptr_eq(&other.marks, &unit.marks) || other.marks == unit.marks)
                    })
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
            Kind::Char(c) if unit.in_autolink() => out.push(*c),
            Kind::Char(c) if unit.entity => {
                out.push_str("&#");
                out.push_str(&u32::from(*c).to_string());
                out.push(';');
            }
            Kind::Char(c) => {
                if unit.escape {
                    out.push('\\');
                }
                out.push(*c);
            }
            Kind::Atom { atom, native } => match atom_source(atom, syntax).filter(|_| *native) {
                Some(source) => {
                    atoms.push((index, out.len()..out.len() + source.len()));
                    out.push_str(&source);
                }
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
    Rendered { text: out, runs, atoms }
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
        encode_value(value, out);
        out.push('"');
    }
    out.push('>');
}

/// Write the value of an attribute of a tag, without its quotes.
pub(crate) fn encode_value(value: &str, out: &mut String) {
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

/// Write `text` with a backslash in front of every character in `special`
/// and of every `&` that would start a character reference.
fn escape(text: &str, special: &str, out: &mut String) {
    for (at, c) in text.char_indices() {
        if special.contains(c) || (c == '&' && entity(&text[at..]).is_some()) {
            out.push('\\');
        }
        out.push(c);
    }
}

/// Write `](destination "title")` for a link value.
pub(crate) fn link_tail(value: &MarkValue, out: &mut String) {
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
fn atom_source(atom: &Atom, syntax: &Syntax) -> Option<String> {
    let get = |key: &str| atom.attrs.get(key).map(String::as_str);
    let mut out = String::new();
    match atom.kind.as_str() {
        atom::IMAGE => {
            out.push_str("![");
            escape(get("alt").unwrap_or(""), syntax.special(), &mut out);
            out.push_str("](");
            destination(get("src")?, &mut out);
            title(get("title"), &mut out);
            out.push(')');
        }
        atom::HTML => out.push_str(get("source")?),
        _ => return syntax.write(atom),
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
        #![proptest_config(ProptestConfig {
            cases: std::env::var_os("PROPTEST_CASES").map_or(2000, |_| ProptestConfig::default().cases),
            ..ProptestConfig::default()
        })]

        /// The spelling the serializer falls back on reads back exactly,
        /// whatever the content. Everything else rests on this.
        #[test]
        fn the_plainest_spelling_is_exact(content in arb_content()) {
            let syntax = Syntax::standard_ref();
            let mut plan = plan(&content, syntax);
            plainest(&mut plan, None, syntax);
            let text = render(&plan, syntax).text;
            prop_assert_eq!(parse_inline_content(&text, syntax), content, "via {:?}", text);
        }
    }
}
