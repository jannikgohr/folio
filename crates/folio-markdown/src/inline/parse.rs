//! The inline parser. It follows the CommonMark delimiter algorithm for
//! emphasis and links, and never fails: text that forms no construct is
//! literal.
//!
//! Next to the Markdown markers it reads a few HTML tags as marks:
//! `<strong>`, `<em>`, `<del>` and `<code>`, their short forms `<b>`, `<i>`
//! and `<s>`, and `<span data-mark="name">` for any other mark. An atom
//! without syntax of its own is `<span data-atom="kind"></span>`. The
//! serializer falls back to these where the markers cannot say what it
//! needs, so every content has a spelling.
//!
//! Syntax beyond that, such as `[[wikilinks]]` and `@mentions`, comes from
//! the rules of a [`Syntax`].
//!
//! Any other complete HTML tag or comment, and a tag from the list above
//! that finds no partner, is an atom that keeps its source.
//! `<https://example.com>` and `<me@example.com>` are links. Character
//! references such as `&amp;` stand for their character.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use folio_model::{Atom, Inline, MarkValue, Marks, is_name, mark};

use super::atom;
use super::entity::{decode, entity};
use super::map::{OffsetMap, UnitSpan};
use super::syntax::Syntax;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConstructKind {
    /// A mark with an opening and a closing marker.
    Mark(String),
    /// An atom. Its whole source is one marker.
    Atom(String),
    /// A backslash escape. The backslash is the marker.
    Escape,
    /// A character reference such as `&amp;`. Its whole source is the
    /// marker and it stands for one character.
    Entity,
    /// The `#`s and the space in front of a heading's text. The prefix is
    /// the marker and the whole heading is the range.
    HeadingPrefix,
    /// The lines that open and close a code or math block. They are the
    /// markers and the whole block is the range.
    Fence,
    /// The line of a divider, which is its one marker and its range.
    Divider,
}

/// A piece of syntax in the buffer. The view shows a construct's markers
/// while the cursor is within its range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Construct {
    pub kind: ConstructKind,
    pub range: Range<usize>,
    pub markers: Vec<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedInline {
    pub content: Inline,
    pub map: OffsetMap,
    /// Sorted by start, outer constructs first.
    pub constructs: Vec<Construct>,
}

/// Link reference definitions, such as `[label]: /url "title"`, collected
/// from a file. Labels match without regard to case and spacing.
#[derive(Clone, Debug, Default)]
pub struct LinkRefs(HashMap<String, (String, Option<String>)>);

impl LinkRefs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a definition. The first one for a label wins.
    pub fn insert(&mut self, label: &str, href: impl Into<String>, title: Option<String>) {
        self.0.entry(Self::normalize(label)).or_insert((href.into(), title));
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Add the definitions of `other` for labels that have none yet.
    pub(crate) fn merge(&mut self, other: LinkRefs) {
        for (label, definition) in other.0 {
            self.0.entry(label).or_insert(definition);
        }
    }

    fn get(&self, label: &str) -> Option<&(String, Option<String>)> {
        self.0.get(&Self::normalize(label))
    }

    fn normalize(label: &str) -> String {
        let collapsed = label.split_whitespace().collect::<Vec<_>>().join(" ");
        // Lower then upper case is close to Unicode case folding.
        collapsed.to_lowercase().to_uppercase()
    }
}

/// Read the text of a block that takes no marks, such as code. Every
/// character is content and nothing is syntax.
pub fn parse_plain(src: &str) -> ParsedInline {
    let mut units = Vec::with_capacity(src.len());
    for (at, ch) in src.char_indices() {
        let len = ch.len_utf8();
        units.push(UnitSpan { content: at as u32, len: len as u32, src: at..at + len });
    }
    ParsedInline {
        content: Inline::plain(src),
        map: OffsetMap { units, buffer_len: src.len(), within: None },
        constructs: Vec::new(),
    }
}

/// Parse the inline source of a block with the standard syntax.
pub fn parse_inline(src: &str) -> ParsedInline {
    parse(src, &LinkRefs::default(), Syntax::standard_ref())
}

/// Parse inline content from a file. `[text][label]`, `[label][]` and
/// `[label]` become links where `refs` defines the label.
pub fn parse_inline_with(src: &str, refs: &LinkRefs) -> ParsedInline {
    parse(src, refs, Syntax::standard_ref())
}

impl Syntax {
    /// Parse the inline source of a block.
    pub fn parse_inline(&self, src: &str) -> ParsedInline {
        parse(src, &LinkRefs::default(), self)
    }

    /// Parse inline content from a file, see [`parse_inline_with`].
    pub fn parse_inline_with(&self, src: &str, refs: &LinkRefs) -> ParsedInline {
        parse(src, refs, self)
    }

    /// Parse the source of a heading: one to six `#`, a space and the
    /// inline text. Returns the level and the parse, with offsets counted
    /// from the first `#`, or `None` when the source has no such prefix.
    pub fn parse_heading(&self, src: &str) -> Option<(u8, ParsedInline)> {
        let level = src.bytes().take_while(|b| *b == b'#').count();
        if !(1..=6).contains(&level) || src.as_bytes().get(level) != Some(&b' ') {
            return None;
        }
        let prefix = level + 1;
        let mut parsed = self.parse_inline(&src[prefix..]);
        for unit in &mut parsed.map.units {
            unit.src = unit.src.start + prefix..unit.src.end + prefix;
        }
        parsed.map.buffer_len += prefix;
        for construct in &mut parsed.constructs {
            construct.range = construct.range.start + prefix..construct.range.end + prefix;
            for marker in &mut construct.markers {
                *marker = marker.start + prefix..marker.end + prefix;
            }
        }
        let markers = std::iter::once(0..prefix).collect();
        let heading = Construct { kind: ConstructKind::HeadingPrefix, range: 0..src.len(), markers };
        parsed.constructs.insert(0, heading);
        Some((level as u8, parsed))
    }
}

pub(crate) fn parse(src: &str, refs: &LinkRefs, syntax: &Syntax) -> ParsedInline {
    parse_tildes(src, refs, syntax, false, true, true)
}

/// Parse inline source into content only, skipping [`OffsetMap`] and
/// [`Construct`] collection.
pub(crate) fn parse_content(src: &str, refs: &LinkRefs, syntax: &Syntax) -> Inline {
    parse_tildes(src, refs, syntax, false, false, false).content
}

/// Parse inline source into content and constructs, skipping [`OffsetMap`].
pub(crate) fn parse_with_constructs(src: &str, syntax: &Syntax) -> (Inline, Vec<Construct>) {
    let parsed = parse_tildes(src, &LinkRefs::default(), syntax, false, false, true);
    (parsed.content, parsed.constructs)
}

/// Parse as [`parse_content`] does, but pair single tildes into
/// strikethrough the way cmark-gfm does: by the flanking rules of `*`, a
/// run of one with a run of one.
pub(crate) fn parse_gfm_tildes_content(src: &str, syntax: &Syntax) -> Inline {
    parse_tildes(src, &LinkRefs::default(), syntax, true, false, false).content
}

fn parse_tildes(
    src: &str,
    refs: &LinkRefs,
    syntax: &Syntax,
    single_tildes: bool,
    need_map: bool,
    need_constructs: bool,
) -> ParsedInline {
    if !syntax.has_special(src) {
        return if need_map {
            parse_plain(src)
        } else {
            ParsedInline { content: Inline::plain(src), map: OffsetMap::default(), constructs: Vec::new() }
        };
    }
    let mut parser = Parser {
        src,
        refs,
        syntax,
        single_tildes,
        need_constructs,
        items: Vec::new(),
        escapes: Vec::new(),
        entities: Vec::new(),
    };
    parser.scan();
    let nodes = process_emphasis(src, parser.items);

    let mut flat = Flattener {
        src,
        content: Inline::new(),
        units: if need_map { Vec::with_capacity(src.len()) } else { Vec::new() },
        constructs: Vec::new(),
        offset: 0,
        need_map,
        need_constructs,
    };
    flat.walk(&nodes, &Marks::new());
    if need_constructs {
        flat.constructs.extend(parser.escapes.into_iter().map(|range| Construct {
            kind: ConstructKind::Escape,
            markers: std::iter::once(range.start..range.start + 1).collect(),
            range,
        }));
        flat.constructs.extend(parser.entities.into_iter().map(|range| Construct {
            kind: ConstructKind::Entity,
            markers: vec![range.clone()],
            range,
        }));
        flat.constructs
            .sort_by_key(|construct| (construct.range.start, std::cmp::Reverse(construct.range.end)));
    }
    ParsedInline {
        content: flat.content,
        map: OffsetMap { units: flat.units, buffer_len: if need_map { src.len() } else { 0 }, within: None },
        constructs: flat.constructs,
    }
}

enum Node {
    Text(Range<usize>),
    Unit { ch: char, src: Range<usize> },
    Marked { name: String, value: MarkValue, open: Range<usize>, close: Range<usize>, children: Vec<Node> },
    Atom { atom: Atom, src: Range<usize> },
}

/// A run of `*`, `_` or `~` that may open or close emphasis.
struct Delim {
    ch: u8,
    /// The part of the run not yet used as a marker.
    range: Range<usize>,
    /// The run's length when scanned, for the rule of three.
    orig: usize,
    can_open: bool,
    can_close: bool,
}

/// A `[` or `![` that may start a link or an image.
struct Bracket {
    range: Range<usize>,
    image: bool,
    /// Cleared once a link forms around the bracket, since links do not nest.
    active: bool,
}

/// An opening tag that may start a mark.
struct Tag {
    range: Range<usize>,
    /// The closing tag it waits for.
    slot: &'static str,
    name: String,
    value: MarkValue,
}

/// What a `<` turned out to start.
enum TagToken {
    Open { slot: &'static str, name: String, value: MarkValue },
    Close(&'static str),
    Atom(Atom),
}

/// The closing slot of a generic `<span>`.
const SPAN: &str = "span";

/// The mark a tag name stands for.
fn tag_mark(name: &str) -> Option<&'static str> {
    match name {
        "strong" | "b" => Some(mark::STRONG),
        "em" | "i" => Some(mark::EM),
        "del" | "s" => Some(mark::STRIKE),
        "code" => Some(mark::CODE),
        _ => None,
    }
}

enum Item {
    Node(Node),
    Delim(Delim),
    Bracket(Bracket),
    Tag(Tag),
}

fn into_node(src: &str, item: Item) -> Node {
    match item {
        Item::Node(node) => node,
        Item::Delim(delim) => Node::Text(delim.range),
        Item::Bracket(bracket) => Node::Text(bracket.range),
        Item::Tag(tag) => html_atom(src, tag.range),
    }
}

/// A tag that forms no mark is raw HTML like any other tag.
fn html_atom(src: &str, range: Range<usize>) -> Node {
    Node::Atom { atom: Atom::new(atom::HTML).with("source", &src[range.clone()]), src: range }
}

fn is_punctuation(c: char) -> bool {
    // Without Unicode tables, everything outside ASCII that is neither a
    // letter, a digit nor whitespace counts as punctuation. That matches
    // CommonMark for symbols and emoji.
    c.is_ascii_punctuation() || (!c.is_ascii() && !c.is_alphanumeric() && !c.is_whitespace())
}

struct Parser<'a> {
    src: &'a str,
    refs: &'a LinkRefs,
    syntax: &'a Syntax,
    single_tildes: bool,
    need_constructs: bool,
    items: Vec<Item>,
    escapes: Vec<Range<usize>>,
    entities: Vec<Range<usize>>,
}

impl Parser<'_> {
    fn byte(&self, index: usize) -> Option<u8> {
        self.src.as_bytes().get(index).copied()
    }

    fn char_at(&self, index: usize) -> Option<char> {
        self.src.get(index..)?.chars().next()
    }

    fn run_len(&self, start: usize, byte: u8) -> usize {
        self.src.as_bytes()[start..].iter().take_while(|b| **b == byte).count()
    }

    fn push_unit(&mut self, ch: char, src: Range<usize>) {
        self.items.push(Item::Node(Node::Unit { ch, src }));
    }

    fn push_text(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        if let Some(Item::Node(Node::Text(prev))) = self.items.last_mut()
            && prev.end == range.start
        {
            prev.end = range.end;
        } else {
            self.items.push(Item::Node(Node::Text(range)));
        }
    }

    /// An escapable character at `index`, if a backslash there would form
    /// an escape.
    fn escaped(&self, index: usize) -> Option<char> {
        match (self.byte(index), self.byte(index + 1)) {
            (Some(b'\\'), Some(next)) if next.is_ascii_punctuation() => Some(next as char),
            _ => None,
        }
    }

    fn scan(&mut self) {
        let bytes = self.src.as_bytes();
        let mut i = 0;
        while let Some(&byte) = bytes.get(i) {
            // A rule of the syntax goes before Markdown.
            if let Some((atom, end)) = self.syntax.read(self.src, i) {
                self.items.push(Item::Node(Node::Atom { atom, src: i..end }));
                i = end;
                continue;
            }
            match byte {
                b'\\' if self.escaped(i).is_some() => {
                    self.push_unit(self.escaped(i).unwrap(), i..i + 2);
                    if self.need_constructs {
                        self.escapes.push(i..i + 2);
                    }
                    i += 2;
                }
                b'&' => match entity(&self.src[i..]) {
                    Some((decoded, len)) => {
                        self.push_unit(decoded, i..i + len);
                        if self.need_constructs {
                            self.entities.push(i..i + len);
                        }
                        i += len;
                    }
                    None => {
                        self.push_text(i..i + 1);
                        i += 1;
                    }
                },
                b'`' => i = self.code_span(i),
                b'*' | b'_' | b'~' => {
                    let len = self.run_len(i, byte);
                    if byte == b'~' && !(len == 2 || (len == 1 && self.single_tildes)) {
                        self.push_text(i..i + len);
                    } else {
                        let delim = self.delimiter(i, len);
                        self.items.push(Item::Delim(delim));
                    }
                    i += len;
                }
                b'[' => {
                    self.items.push(Item::Bracket(Bracket { range: i..i + 1, image: false, active: true }));
                    i += 1;
                }
                // Not where a rule reads the bracket as its own.
                b'!' if self.byte(i + 1) == Some(b'[') && self.syntax.read(self.src, i + 1).is_none() => {
                    self.items.push(Item::Bracket(Bracket { range: i..i + 2, image: true, active: true }));
                    i += 2;
                }
                b']' => i = self.close_bracket(i),
                b'<' => match self.tag(i) {
                    Some((TagToken::Open { slot, name, value }, end)) => {
                        self.items.push(Item::Tag(Tag { range: i..end, slot, name, value }));
                        i = end;
                    }
                    Some((TagToken::Close(slot), end)) => {
                        self.close_tag(i..end, slot);
                        i = end;
                    }
                    Some((TagToken::Atom(atom), end)) => {
                        self.items.push(Item::Node(Node::Atom { atom, src: i..end }));
                        i = end;
                    }
                    None => i = self.angle(i),
                },
                _ => {
                    let start = i;
                    i += 1;
                    while i < bytes.len() && !self.syntax.is_special_byte(bytes[i]) {
                        i += 1;
                    }
                    self.push_text(start..i);
                }
            }
        }
    }

    /// Parse a code span that opens at `start`. Returns where to continue.
    fn code_span(&mut self, start: usize) -> usize {
        let fence = self.run_len(start, b'`');
        let mut search = start + fence;
        let close = loop {
            let Some(found) = self.src[search..].find('`') else { break None };
            let at = search + found;
            let len = self.run_len(at, b'`');
            if len == fence {
                break Some(at);
            }
            search = at + len;
        };
        let Some(close) = close else {
            self.push_text(start..start + fence);
            return start + fence;
        };
        let (mut from, mut to) = (start + fence, close);
        let content = &self.src[from..to];
        // One space of padding on each side is not content, unless the span
        // holds nothing but spaces.
        if content.len() >= 2
            && content.starts_with(' ')
            && content.ends_with(' ')
            && content.bytes().any(|b| b != b' ')
        {
            from += 1;
            to -= 1;
        }
        self.items.push(Item::Node(Node::Marked {
            name: mark::CODE.to_owned(),
            value: MarkValue::On,
            open: start..from,
            close: to..close + fence,
            children: vec![Node::Text(from..to)],
        }));
        close + fence
    }

    fn delimiter(&self, start: usize, len: usize) -> Delim {
        let before = self.src[..start].chars().next_back();
        let after = self.char_at(start + len);
        let before_space = before.is_none_or(char::is_whitespace);
        let after_space = after.is_none_or(char::is_whitespace);
        let before_punct = before.is_some_and(is_punctuation);
        let after_punct = after.is_some_and(is_punctuation);
        let left = !after_space && (!after_punct || before_space || before_punct);
        let right = !before_space && (!before_punct || after_space || after_punct);
        let ch = self.src.as_bytes()[start];
        // Underscores do not form emphasis inside a word.
        let (can_open, can_close) = match ch {
            b'_' => (left && (!right || before_punct), right && (!left || after_punct)),
            _ => (left, right),
        };
        Delim { ch, range: start..start + len, orig: len, can_open, can_close }
    }

    /// Handle a `<` that starts none of the tags that stand for marks: an
    /// autolink, raw HTML or a plain character. Returns where to continue.
    fn angle(&mut self, start: usize) -> usize {
        if let Some((href, end)) = autolink(&self.src[start..]) {
            let end = start + end;
            self.items.push(Item::Node(Node::Marked {
                name: mark::LINK.to_owned(),
                value: MarkValue::Attrs(BTreeMap::from([("href".to_owned(), href)])),
                open: start..start + 1,
                close: end - 1..end,
                children: vec![Node::Text(start + 1..end - 1)],
            }));
            self.close_brackets();
            return end;
        }
        if let Some(len) = html_tag(&self.src[start..]) {
            let end = start + len;
            self.items.push(Item::Node(html_atom(self.src, start..end)));
            return end;
        }
        self.push_text(start..start + 1);
        start + 1
    }

    /// Links do not nest, so once one has formed, no earlier bracket may
    /// open another around it.
    fn close_brackets(&mut self) {
        for item in &mut self.items {
            if let Item::Bracket(bracket) = item
                && !bracket.image
            {
                bracket.active = false;
            }
        }
    }

    /// Read the tag at `start`, where a `<` stands. Returns what it is and
    /// the offset behind it.
    fn tag(&self, start: usize) -> Option<(TagToken, usize)> {
        let closing = self.byte(start + 1) == Some(b'/');
        let name_start = start + 1 + usize::from(closing);
        let name_len =
            self.src.as_bytes()[name_start..].iter().take_while(|b| b.is_ascii_alphabetic()).count();
        let name = &self.src[name_start..name_start + name_len];
        let after = name_start + name_len;
        let slot = if name == SPAN { SPAN } else { tag_mark(name)? };
        if closing {
            return (self.byte(after) == Some(b'>')).then_some((TagToken::Close(slot), after + 1));
        }
        if slot == SPAN {
            return self.span_tag(after);
        }
        let open = TagToken::Open { slot, name: slot.to_owned(), value: MarkValue::On };
        (self.byte(after) == Some(b'>')).then_some((open, after + 1))
    }

    /// Read the attributes of a `<span` that end at `>`. The first names a
    /// mark or an atom, the others are its attributes.
    fn span_tag(&self, mut i: usize) -> Option<(TagToken, usize)> {
        let mut pairs = Vec::new();
        loop {
            let spaces = self.src.as_bytes()[i..].iter().take_while(|b| matches!(b, b' ' | b'\t')).count();
            i += spaces;
            if self.byte(i) == Some(b'>') {
                i += 1;
                break;
            }
            if spaces == 0 {
                return None;
            }
            let rest = self.src[i..].strip_prefix("data-")?;
            let key_len = rest.find('=')?;
            let key = &rest[..key_len];
            let value = rest[key_len + 1..].strip_prefix('"')?;
            let value_len = value.find('"')?;
            if !is_name(key) {
                return None;
            }
            pairs.push((key.to_owned(), decode(&value[..value_len])));
            i += "data-".len() + key_len + 2 + value_len + 1;
        }
        let mut pairs = pairs.into_iter();
        let (role, name) = pairs.next().filter(|(_, name)| is_name(name))?;
        let mut attrs = BTreeMap::new();
        for (key, value) in pairs {
            // A repeated attribute has no single meaning.
            if attrs.insert(key, value).is_some() {
                return None;
            }
        }
        match role.as_str() {
            "mark" => {
                let value = if attrs.is_empty() { MarkValue::On } else { MarkValue::Attrs(attrs) };
                Some((TagToken::Open { slot: SPAN, name, value }, i))
            }
            // An atom has no content, so its closing tag follows at once.
            "atom" => {
                self.src[i..].strip_prefix("</span>")?;
                Some((TagToken::Atom(Atom { kind: name, attrs }), i + "</span>".len()))
            }
            _ => None,
        }
    }

    /// Handle the closing tag at `range`. It pairs with the nearest opening
    /// tag of its slot. Like a link, the pair needs content.
    fn close_tag(&mut self, range: Range<usize>, slot: &'static str) {
        let open = self.items.iter().rposition(|item| matches!(item, Item::Tag(tag) if tag.slot == slot));
        let Some(index) = open.filter(|index| index + 1 < self.items.len()) else {
            self.items.push(Item::Node(html_atom(self.src, range)));
            return;
        };
        let inner = self.items.split_off(index + 1);
        let Some(Item::Tag(tag)) = self.items.pop() else { unreachable!() };
        let children = process_emphasis(self.src, inner);
        self.items.push(Item::Node(Node::Marked {
            name: tag.name,
            value: tag.value,
            open: tag.range,
            close: range,
            children,
        }));
    }

    /// Handle a `]` at `at`. Returns where to continue.
    fn close_bracket(&mut self, at: usize) -> usize {
        let literal_close = |parser: &mut Self| {
            parser.push_text(at..at + 1);
            at + 1
        };
        let Some(index) = self.items.iter().rposition(|item| matches!(item, Item::Bracket(_))) else {
            return literal_close(self);
        };
        let Item::Bracket(bracket) = &self.items[index] else { unreachable!() };
        let (range, image, active) = (bracket.range.clone(), bracket.image, bracket.active);
        // A link needs text. An image may have an empty description.
        let has_content = image || index + 1 < self.items.len();
        let tail = if active && has_content {
            self.link_tail(at + 1).or_else(|| self.reference(at + 1, &self.src[range.end..at]))
        } else {
            None
        };
        let Some((href, title, end)) = tail else {
            // The bracket did not become a link, so it is text.
            self.items[index] = Item::Node(Node::Text(range));
            return literal_close(self);
        };

        let inner = self.items.split_off(index + 1);
        self.items.pop();
        let children = process_emphasis(self.src, inner);
        if image {
            let mut alt = String::new();
            plain_text(self.src, &children, &mut alt);
            let mut atom = Atom::new(atom::IMAGE).with("src", href);
            if !alt.is_empty() {
                atom = atom.with("alt", alt);
            }
            if let Some(title) = title {
                atom = atom.with("title", title);
            }
            self.items.push(Item::Node(Node::Atom { atom, src: range.start..end }));
        } else {
            let mut attrs = BTreeMap::from([("href".to_owned(), href)]);
            if let Some(title) = title {
                attrs.insert("title".to_owned(), title);
            }
            self.items.push(Item::Node(Node::Marked {
                name: mark::LINK.to_owned(),
                value: MarkValue::Attrs(attrs),
                open: range,
                close: at..end,
                children,
            }));
            self.close_brackets();
        }
        end
    }

    /// Resolve a reference link whose closing bracket ends at `at`: a
    /// second bracket pair with a label, an empty pair, or nothing, in
    /// which case `own` is the label. Returns the destination, the title
    /// and the offset behind the reference.
    fn reference(&self, at: usize, own: &str) -> Option<(String, Option<String>, usize)> {
        if self.refs.is_empty() {
            return None;
        }
        let (label, end) = match self.src[at..].strip_prefix('[') {
            Some(rest) => {
                let mut len = None;
                let mut bytes = rest.bytes().enumerate();
                while let Some((offset, byte)) = bytes.next() {
                    match byte {
                        b'\\' => {
                            bytes.next();
                        }
                        b'[' => return None,
                        b']' => {
                            len = Some(offset);
                            break;
                        }
                        _ => {}
                    }
                }
                let len = len?;
                let label = if rest[..len].trim().is_empty() { own } else { &rest[..len] };
                (label, at + 1 + len + 1)
            }
            None => (own, at),
        };
        let (href, title) = self.refs.get(label)?;
        Some((href.clone(), title.clone(), end))
    }

    /// Parse `(destination "title")` at `at`. Returns the destination, the
    /// title and the offset after the closing parenthesis.
    fn link_tail(&self, at: usize) -> Option<(String, Option<String>, usize)> {
        if self.byte(at) != Some(b'(') {
            return None;
        }
        let skip_spaces = |mut i: usize| {
            while matches!(self.byte(i), Some(b' ' | b'\t' | b'\n')) {
                i += 1;
            }
            i
        };
        let mut i = skip_spaces(at + 1);
        let mut href = String::new();
        if self.byte(i) == Some(b'<') {
            i += 1;
            loop {
                let c = self.char_at(i)?;
                match c {
                    '>' => break,
                    '<' | '\n' => return None,
                    '\\' if self.escaped(i).is_some() => {
                        href.push(self.escaped(i)?);
                        i += 2;
                    }
                    '&' if entity(&self.src[i..]).is_some() => {
                        let (decoded, len) = entity(&self.src[i..])?;
                        href.push(decoded);
                        i += len;
                    }
                    c => {
                        href.push(c);
                        i += c.len_utf8();
                    }
                }
            }
            i += 1;
        } else {
            let mut depth = 0;
            loop {
                let c = self.char_at(i)?;
                match c {
                    '\\' if self.escaped(i).is_some() => {
                        href.push(self.escaped(i)?);
                        i += 2;
                        continue;
                    }
                    '&' if entity(&self.src[i..]).is_some() => {
                        let (decoded, len) = entity(&self.src[i..])?;
                        href.push(decoded);
                        i += len;
                        continue;
                    }
                    '(' => depth += 1,
                    ')' if depth == 0 => break,
                    ')' => depth -= 1,
                    c if c.is_ascii_whitespace() || c.is_ascii_control() => break,
                    _ => {}
                }
                href.push(c);
                i += c.len_utf8();
            }
            if depth != 0 {
                return None;
            }
        }

        let after_dest = i;
        i = skip_spaces(i);
        let mut title = None;
        if i > after_dest
            && let Some(quote @ (b'"' | b'\'' | b'(')) = self.byte(i)
        {
            let close = if quote == b'(' { ')' } else { quote as char };
            let mut text = String::new();
            i += 1;
            loop {
                let c = self.char_at(i)?;
                if c == close {
                    break;
                }
                if c == '(' && close == ')' {
                    return None;
                }
                if c == '\\' && self.escaped(i).is_some() {
                    text.push(self.escaped(i)?);
                    i += 2;
                } else if let Some((decoded, len)) = entity(&self.src[i..]).filter(|_| c == '&') {
                    text.push(decoded);
                    i += len;
                } else {
                    text.push(c);
                    i += c.len_utf8();
                }
            }
            title = Some(text);
            i = skip_spaces(i + 1);
        }
        (self.byte(i) == Some(b')')).then_some((href, title, i + 1))
    }
}

/// The autolink at the start of `text`, which begins with `<`: an absolute
/// URI or an email address in angle brackets. Returns the link destination
/// and the length up to and including the `>`.
pub(crate) fn autolink(text: &str) -> Option<(String, usize)> {
    let end = text.find('>')?;
    let body = &text[1..end];
    if body.is_empty() || body.chars().any(|c| c.is_ascii_control() || c == ' ' || c == '<') {
        return None;
    }
    let scheme = body.split(':').next().filter(|scheme| scheme.len() < body.len());
    let is_uri = scheme.is_some_and(|scheme| {
        (2..=32).contains(&scheme.len())
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    });
    if is_uri {
        return Some((body.to_owned(), end + 1));
    }
    is_email(body).then(|| (format!("mailto:{body}"), end + 1))
}

/// Whether `text` is an email address as CommonMark defines it.
fn is_email(text: &str) -> bool {
    let Some((local, domain)) = text.split_once('@') else { return false };
    let label = |label: &str| {
        (1..=63).contains(&label.len())
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    };
    !local.is_empty()
        && local.bytes().all(|b| b.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(&b))
        && domain.split('.').all(label)
}

/// The length of the raw HTML at the start of `text`, which begins with
/// `<`: an opening or closing tag, a comment, a processing instruction, a
/// declaration or a CDATA section.
fn html_tag(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let through = |from: usize, close: &str| text[from..].find(close).map(|at| from + at + close.len());
    if text.starts_with("<!-->") {
        return Some(5);
    }
    if text.starts_with("<!--->") {
        return Some(6);
    }
    if text.starts_with("<!--") {
        return through(4, "-->");
    }
    if text.starts_with("<?") {
        return through(2, "?>");
    }
    if text.starts_with("<![CDATA[") {
        return through(9, "]]>");
    }
    if text.starts_with("<!") && bytes.get(2).is_some_and(u8::is_ascii_alphabetic) {
        return through(2, ">");
    }

    let at = |i: usize| bytes.get(i).copied();
    let spaces = |mut i: usize| {
        while matches!(at(i), Some(b' ' | b'\t' | b'\n')) {
            i += 1;
        }
        i
    };
    let name = |mut i: usize| {
        if !at(i).is_some_and(|b| b.is_ascii_alphabetic()) {
            return None;
        }
        while at(i).is_some_and(|b| b.is_ascii_alphanumeric() || b == b'-') {
            i += 1;
        }
        Some(i)
    };
    if at(1) == Some(b'/') {
        let i = spaces(name(2)?);
        return (at(i) == Some(b'>')).then_some(i + 1);
    }
    let mut i = name(1)?;
    loop {
        let after = spaces(i);
        match at(after)? {
            b'>' => return Some(after + 1),
            b'/' => return (at(after + 1) == Some(b'>')).then_some(after + 2),
            // An attribute needs whitespace in front.
            _ if after == i => return None,
            b if b.is_ascii_alphabetic() || b == b'_' || b == b':' => {}
            _ => return None,
        }
        i = after;
        while at(i).is_some_and(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b)) {
            i += 1;
        }
        let equals = spaces(i);
        if at(equals) != Some(b'=') {
            continue;
        }
        i = spaces(equals + 1);
        match at(i)? {
            quote @ (b'"' | b'\'') => {
                i = i + 1 + text[i + 1..].find(quote as char)? + 1;
            }
            _ => {
                let start = i;
                while at(i).is_some_and(|b| !b" \t\n\"'=<>`".contains(&b)) {
                    i += 1;
                }
                if i == start {
                    return None;
                }
            }
        }
    }
}

fn plain_text(src: &str, nodes: &[Node], out: &mut String) {
    for node in nodes {
        match node {
            Node::Text(range) => out.push_str(&src[range.clone()]),
            Node::Unit { ch, .. } => out.push(*ch),
            Node::Marked { children, .. } => plain_text(src, children, out),
            Node::Atom { atom, .. } => {
                let text = atom.attrs.get("label").or_else(|| atom.attrs.get("target"));
                out.push_str(text.or_else(|| atom.attrs.get("alt")).map_or("", String::as_str));
            }
        }
    }
}

/// Pair up delimiter runs into emphasis, strong and strikethrough. This is
/// the CommonMark "process emphasis" procedure. Runs that find no partner
/// become text.
fn process_emphasis(src: &str, mut items: Vec<Item>) -> Vec<Node> {
    // Brackets that found no partner are text, and tags are raw HTML.
    for item in &mut items {
        *item = Item::Node(match item {
            Item::Bracket(bracket) => Node::Text(bracket.range.clone()),
            Item::Tag(tag) => html_atom(src, tag.range.clone()),
            _ => continue,
        });
    }

    // For each kind of closing run, the index below which no opener for it
    // is left. Without this, text with many closing runs and nothing to
    // close looks back over all of it for each one.
    let mut bottoms = [0usize; 18];
    let bottom_of = |closing: &Delim| {
        let ch = match closing.ch {
            b'*' => 0,
            b'_' => 1,
            _ => 2,
        };
        ch * 6 + usize::from(closing.can_open) * 3 + closing.orig % 3
    };

    let mut closer = 0;
    while closer < items.len() {
        let Item::Delim(closing) = &items[closer] else {
            closer += 1;
            continue;
        };
        if !closing.can_close {
            closer += 1;
            continue;
        }
        let bottom = bottom_of(closing);
        let opener = (bottoms[bottom]..closer).rev().find(|&index| match &items[index] {
            Item::Delim(opening) => {
                opening.ch == closing.ch
                    && opening.can_open
                    && !breaks_rule_of_three(opening, closing)
                    && (opening.ch != b'~' || opening.orig == closing.orig)
            }
            _ => false,
        });
        let Some(opener) = opener else {
            bottoms[bottom] = closer;
            if !closing.can_open {
                // It can neither close anything nor open anything later.
                let range = closing.range.clone();
                items[closer] = Item::Node(Node::Text(range));
            }
            closer += 1;
            continue;
        };

        let ch = closing.ch;
        let closing_len = closing.range.len();
        let Item::Delim(opening) = &mut items[opener] else { unreachable!() };
        let used = if ch == b'~' {
            closing_len
        } else if opening.range.len() >= 2 && closing_len >= 2 {
            2
        } else {
            1
        };
        // Markers come from the inner ends of both runs.
        let open = opening.range.end - used..opening.range.end;
        opening.range.end -= used;
        let opener_spent = opening.range.is_empty();
        let Item::Delim(closing) = &mut items[closer] else { unreachable!() };
        let close = closing.range.start..closing.range.start + used;
        closing.range.start += used;
        let closer_spent = closing.range.is_empty();

        // The items behind the opener change places now, so what was known
        // about them no longer holds.
        for bottom in &mut bottoms {
            *bottom = (*bottom).min(opener + 1);
        }
        let children = items.drain(opener + 1..closer).map(|item| into_node(src, item)).collect();
        let name = match (ch, used) {
            (b'~', _) => mark::STRIKE,
            (_, 2) => mark::STRONG,
            _ => mark::EM,
        }
        .to_owned();
        items.insert(
            opener + 1,
            Item::Node(Node::Marked { name, value: MarkValue::On, open, close, children }),
        );
        // The closing run now sits right behind the new node. If it has
        // characters left, it gets another turn.
        closer = opener + 2;
        if opener_spent {
            items.remove(opener);
            closer -= 1;
        }
        if closer_spent {
            items.remove(closer);
        }
    }
    items.into_iter().map(|item| into_node(src, item)).collect()
}

/// A run that can both open and close must not pair with another when their
/// lengths add up to a multiple of three, unless both are multiples of
/// three. This is what makes `*a**b*` one emphasis with literal stars.
fn breaks_rule_of_three(opening: &Delim, closing: &Delim) -> bool {
    closing.ch != b'~'
        && (opening.can_close || closing.can_open)
        && (opening.orig + closing.orig).is_multiple_of(3)
        && !(opening.orig.is_multiple_of(3) && closing.orig.is_multiple_of(3))
}

struct Flattener<'a> {
    src: &'a str,
    content: Inline,
    units: Vec<UnitSpan>,
    constructs: Vec<Construct>,
    offset: u32,
    need_map: bool,
    need_constructs: bool,
}

impl Flattener<'_> {
    fn walk(&mut self, nodes: &[Node], marks: &Marks) {
        for node in nodes {
            match node {
                Node::Text(range) => {
                    let text = &self.src[range.clone()];
                    if text.is_empty() {
                        continue;
                    }
                    self.content.push_text(text, marks);
                    if self.need_map {
                        let base = range.start;
                        let mut offset = self.offset;
                        for (rel, ch) in text.char_indices() {
                            let len = ch.len_utf8() as u32;
                            let start = base + rel;
                            self.units.push(UnitSpan {
                                content: offset,
                                len,
                                src: start..start + len as usize,
                            });
                            offset += len;
                        }
                        self.offset = offset;
                    }
                }
                Node::Unit { ch, src } => {
                    let len = ch.len_utf8() as u32;
                    self.content.push_char(*ch, marks);
                    if self.need_map {
                        self.units.push(UnitSpan { content: self.offset, len, src: src.clone() });
                        self.offset += len;
                    }
                }
                Node::Marked { name, value, open, close, children } => {
                    if self.need_constructs {
                        self.constructs.push(Construct {
                            kind: ConstructKind::Mark(name.clone()),
                            range: open.start..close.end,
                            markers: vec![open.clone(), close.clone()],
                        });
                    }
                    let mut inner = marks.clone();
                    inner.insert(name.clone(), value.clone());
                    self.walk(children, &inner);
                }
                Node::Atom { atom, src } => {
                    if self.need_constructs {
                        self.constructs.push(Construct {
                            kind: ConstructKind::Atom(atom.kind.clone()),
                            range: src.clone(),
                            markers: vec![src.clone()],
                        });
                    }
                    self.content.push_atom(atom.clone(), marks);
                    if self.need_map {
                        self.units.push(UnitSpan { content: self.offset, len: 1, src: src.clone() });
                        self.offset += 1;
                    }
                }
            }
        }
    }
}
