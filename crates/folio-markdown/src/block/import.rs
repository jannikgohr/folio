//! Markdown to blocks. `pulldown-cmark` finds the block structure. The
//! text of each block goes through Folio's inline parser as source, with
//! the line prefixes of its containers taken off.

use std::ops::Range;

use folio_model::{AttrValue, Attrs, Block, Inline, MarkValue, kind};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, LinkType, Options, Parser, Tag};

use super::export::canonical;
use super::{EMPTY, attr, wrap};
use crate::inline::parse::{LinkRefs, parse_content};
use crate::inline::serialize::link_tail;
use crate::inline::syntax::Syntax;

/// A block as it stands in the file, before inline parsing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Raw {
    pub kind: String,
    pub attrs: Attrs,
    pub text: RawText,
    pub children: Vec<Raw>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RawText {
    None,
    /// Inline Markdown.
    Source(String),
    /// Text taken as it is.
    Plain(String),
}

impl Raw {
    fn new(kind: &str, text: RawText) -> Self {
        Raw { kind: kind.to_owned(), attrs: Attrs::new(), text, children: Vec::new() }
    }

    pub(crate) fn source(kind: &str, source: impl Into<String>) -> Self {
        Raw::new(kind, RawText::Source(source.into()))
    }

    pub(crate) fn attr(mut self, key: &str, value: impl Into<AttrValue>) -> Self {
        self.attrs.insert(key.to_owned(), value.into());
        self
    }
}

/// Read a Markdown file. This never fails: what Folio does not model comes
/// back as opaque blocks or as text.
pub fn import(markdown: &str) -> Vec<Block> {
    Syntax::standard_ref().import(markdown)
}

impl Syntax {
    /// Read a Markdown file with this inline syntax, see [`import`].
    pub fn import(&self, markdown: &str) -> Vec<Block> {
        import_with(markdown, self)
    }
}

fn import_with(markdown: &str, syntax: &Syntax) -> Vec<Block> {
    let (raw, refs) = import_raw(markdown);
    let blocks: Vec<Block> = raw.into_iter().map(|raw| finish(raw, &refs, syntax)).collect();
    // A block in the spelling for what Markdown has no syntax for can say
    // anything about its attributes. Only such a file needs this pass.
    if markdown.contains(wrap::CLOSE) { canonical(&blocks) } else { blocks }
}

fn finish(raw: Raw, refs: &LinkRefs, syntax: &Syntax) -> Block {
    let text = match raw.text {
        RawText::None => Inline::new(),
        RawText::Source(source) => parse_content(&source, refs, syntax),
        RawText::Plain(text) => Inline::plain(&text),
    };
    Block {
        kind: raw.kind,
        attrs: raw.attrs,
        text,
        children: raw.children.into_iter().map(|child| finish(child, refs, syntax)).collect(),
    }
}

pub(crate) fn import_raw(markdown: &str) -> (Vec<Raw>, LinkRefs) {
    // A last line without a line ending ends like any other, so that a
    // task box there is a task: pulldown-cmark wants a blank behind it.
    let normalized;
    let src = if markdown.contains('\r') || !markdown.is_empty() && !markdown.ends_with('\n') {
        let mut text = markdown.replace("\r\n", "\n").replace('\r', "\n");
        if !text.ends_with('\n') {
            text.push('\n');
        }
        normalized = text;
        &normalized
    } else {
        markdown
    };
    // Frontmatter opens the file and is cut off before the block parser
    // runs, which would also look for it inside quotes.
    match frontmatter(src) {
        Some((text, rest)) => {
            let (mut blocks, refs) = read(rest);
            blocks.insert(0, Raw::new(kind::FRONTMATTER, RawText::Plain(text.to_owned())));
            (blocks, refs)
        }
        None => read(src),
    }
}

/// Split `---`, some lines and `---` off the start of a file. The first
/// line of frontmatter is not empty, which tells it from a divider.
fn frontmatter(src: &str) -> Option<(&str, &str)> {
    let body = src.strip_prefix("---\n").filter(|body| !body.starts_with('\n'))?;
    let mut at = 0;
    for line in body.split_inclusive('\n') {
        if line.trim_end_matches('\n') == "---" {
            return Some((body[..at].strip_suffix('\n')?, &body[at + line.len()..]));
        }
        at += line.len();
    }
    None
}

fn read(src: &str) -> (Vec<Raw>, LinkRefs) {
    // Footnote definitions are on so that `[^1]: word` is not taken for a
    // link reference definition. Task lists are on because a box alone on
    // the first line of an item ends the item at the next blank line.
    let parser =
        Parser::new_ext(src, Options::ENABLE_FOOTNOTES | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS);
    let mut refs = LinkRefs::new();
    for (label, def) in parser.reference_definitions().iter() {
        refs.insert(label, def.dest.to_string(), def.title.as_ref().map(|title| title.to_string()));
    }
    let events: Vec<(Event<'_>, Range<usize>)> = parser.into_offset_iter().collect();
    let mut reader =
        Reader { src, events, at: 0, quotes: 0, indent: 0, boundary: 0, inner_refs: LinkRefs::new() };
    let blocks = reader.blocks(src.len());
    refs.merge(reader.inner_refs);
    (blocks, refs)
}

struct Reader<'a> {
    src: &'a str,
    events: Vec<(Event<'a>, Range<usize>)>,
    at: usize,
    /// How many quotes enclose the current position.
    quotes: usize,
    /// Where the content of the enclosing list items starts, counted from
    /// the innermost quote.
    indent: usize,
    /// Where the previous block ended. Text that stands directly in a
    /// list item has no event of its own, so its start is found from here.
    boundary: usize,
    /// Link reference definitions found inside blocks that keep their
    /// source.
    inner_refs: LinkRefs,
}

fn is_block(tag: &Tag<'_>) -> bool {
    !matches!(
        tag,
        Tag::Emphasis
            | Tag::Strong
            | Tag::Strikethrough
            | Tag::Superscript
            | Tag::Subscript
            | Tag::Link { .. }
            | Tag::Image { .. }
    )
}

fn blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\x0b' | '\x0c')
}

impl<'a> Reader<'a> {
    /// Read blocks up to the end of the enclosing container, which ends at
    /// `end` in the source.
    fn blocks(&mut self, end: usize) -> Vec<Raw> {
        let mut out: Vec<Raw> = Vec::new();
        while let Some((event, range)) = self.events.get(self.at).cloned() {
            let tag = match event {
                Event::End(_) => {
                    self.at += 1;
                    break;
                }
                Event::Rule => {
                    self.at += 1;
                    self.boundary = range.end;
                    out.push(Raw::new(kind::DIVIDER, RawText::None));
                    continue;
                }
                Event::Start(tag) if is_block(&tag) => tag,
                // Inline content directly in a list item: a paragraph of a
                // tight list.
                _ => {
                    let starts = self.skip_inline();
                    let next = self.events.get(self.at).map_or(end, |(event, range)| match event {
                        Event::End(_) => end,
                        _ => range.start,
                    });
                    let start = self.boundary
                        + self.src[self.boundary..next]
                            .find(|c: char| !blank(c) && c != '\n' && c != '>')
                            .unwrap_or(next - self.boundary);
                    let source = self.text_lines(start..next, &starts);
                    out.push(match math_block(&source) {
                        Some(formula) => Raw::new(kind::MATH, RawText::Plain(formula.to_owned())),
                        None => Raw::source(kind::PARAGRAPH, source),
                    });
                    self.boundary = next;
                    continue;
                }
            };
            self.at += 1;
            match tag {
                Tag::Paragraph => {
                    let starts = self.skip_inline();
                    self.at += 1;
                    let source = self.text_lines(range.clone(), &starts);
                    out.push(match math_block(&source) {
                        Some(formula) => Raw::new(kind::MATH, RawText::Plain(formula.to_owned())),
                        None => Raw::source(kind::PARAGRAPH, source),
                    });
                }
                Tag::Heading { level, .. } => {
                    let starts = self.skip_inline();
                    self.at += 1;
                    let source = self.heading(range.clone(), &starts);
                    out.push(Raw::source(kind::HEADING, source).attr(attr::LEVEL, level as i64));
                }
                Tag::BlockQuote(_) => {
                    self.quotes += 1;
                    let indent = std::mem::take(&mut self.indent);
                    let children = self.blocks(range.end);
                    self.indent = indent;
                    self.quotes -= 1;
                    out.push(Raw { children, ..Raw::new(kind::QUOTE, RawText::None) });
                }
                Tag::List(start) => self.list(start, &mut out),
                Tag::Table(alignments) => {
                    let mut table = Raw::new(kind::TABLE, RawText::None);
                    let align: String = alignments
                        .iter()
                        .map(|alignment| match alignment {
                            Alignment::Left => 'l',
                            Alignment::Center => 'c',
                            Alignment::Right => 'r',
                            Alignment::None => '-',
                        })
                        .collect();
                    if align.chars().any(|c| c != '-') {
                        table = table.attr(attr::ALIGN, align.as_str());
                    }
                    // The head and each row below it: a list of cells.
                    while let Some((Event::Start(Tag::TableHead | Tag::TableRow), _)) =
                        self.events.get(self.at)
                    {
                        self.at += 1;
                        let mut row = Raw::new(kind::TABLE_ROW, RawText::None);
                        while let Some((Event::Start(Tag::TableCell), cell)) =
                            self.events.get(self.at).cloned()
                        {
                            self.at += 1;
                            self.skip_inline();
                            self.at += 1;
                            row.children.push(Raw::source(kind::TABLE_CELL, cell_source(&self.src[cell])));
                        }
                        // The end of the row.
                        self.at += 1;
                        table.children.push(row);
                    }
                    // The end of the table.
                    self.at += 1;
                    out.push(table);
                }
                Tag::CodeBlock(code) => {
                    let mut block = Raw::new(kind::CODE_BLOCK, RawText::Plain(self.verbatim()));
                    if matches!(code, CodeBlockKind::Fenced(_)) {
                        let line = self.src[range.clone()].lines().next().unwrap_or("");
                        let fence = line.chars().next().unwrap_or('`');
                        let info = line.trim_start_matches(fence).trim_matches(blank);
                        if !info.is_empty() {
                            block = block.attr(attr::INFO, info);
                        }
                    }
                    out.push(block);
                }
                Tag::HtmlBlock => {
                    // Up to three blanks may stand in front of the block.
                    // Kept, they would push it into another container when
                    // it is written out again.
                    // In a list item, a block that runs to the end of the
                    // item takes the empty lines in front of that end.
                    let html = self.verbatim();
                    let html = html.trim_start_matches(blank).trim_end_matches('\n').to_owned();
                    out.push(match html.as_str() {
                        EMPTY => Raw::source(kind::PARAGRAPH, ""),
                        _ => Raw::new(kind::OPAQUE, RawText::Plain(html)),
                    });
                }
                // A footnote definition, or anything a later version of the
                // parser adds: keep the source.
                _ => {
                    let mut edits = self.reference_links();
                    let lazy: Vec<_> = self
                        .lazy_lines(range.clone())
                        .into_iter()
                        .filter(|(line, _)| {
                            !edits.iter().any(|(link, _)| link.start < line.end && line.start < link.end)
                        })
                        .collect();
                    edits.extend(lazy);
                    edits.sort_by_key(|(edit, _)| edit.start);
                    self.skip_block();
                    // A lazy line reads differently once it is written out
                    // with its full prefix. Take the block as its source
                    // reads on its own, so that a save changes nothing.
                    let alone = self.raw_lines(range.clone(), &[]).len() >= self.src.trim_end().len();
                    let source = self.raw_lines(range.clone(), &edits);
                    let opaque = Raw::new(kind::OPAQUE, RawText::Plain(source.clone()));
                    if alone {
                        out.push(opaque);
                    } else {
                        let (blocks, refs) = read(&source);
                        self.inner_refs.merge(refs);
                        if blocks == [opaque.clone()] {
                            out.push(opaque);
                        } else {
                            out.extend(blocks);
                        }
                    }
                }
            }
            self.boundary = range.end;
        }
        pair(out)
    }

    /// Skip inline events up to the next block event. Returns where each
    /// skipped event starts when inside a quote.
    fn skip_inline(&mut self) -> Vec<usize> {
        let mut starts = Vec::new();
        let mut depth = 0usize;
        let collect = self.quotes > 0;
        while let Some((event, range)) = self.events.get(self.at) {
            match event {
                Event::Rule => break,
                // The item that holds the paragraph has the box.
                Event::TaskListMarker(_) => {
                    self.at += 1;
                    continue;
                }
                Event::Start(tag) if is_block(tag) => break,
                Event::Start(_) => depth += 1,
                Event::End(_) if depth == 0 => break,
                Event::End(_) => depth -= 1,
                _ => {}
            }
            if collect {
                starts.push(range.start);
            }
            self.at += 1;
        }
        starts
    }

    /// The reference links in the block whose start event was just read,
    /// each as the stretch of source that names its reference and the
    /// inline destination and title to put there. A block that keeps its
    /// source would lose them with the definitions.
    fn reference_links(&self) -> Vec<(Range<usize>, String)> {
        let mut links = Vec::new();
        let mut depth = 0usize;
        for (event, range) in &self.events[self.at..] {
            match event {
                Event::End(_) if depth == 0 => break,
                Event::End(_) => depth -= 1,
                Event::Start(tag) => {
                    depth += 1;
                    let (Tag::Link { link_type, dest_url, title, .. }
                    | Tag::Image { link_type, dest_url, title, .. }) = tag
                    else {
                        continue;
                    };
                    // The range of `[label][]` leaves out the `[]`.
                    let mut end = range.end;
                    if *link_type == LinkType::Collapsed && self.src[end..].starts_with("[]") {
                        end += 2;
                    }
                    let source = &self.src[range.start..end];
                    let label = match link_type {
                        LinkType::Shortcut => source.len() - 1,
                        LinkType::Collapsed => source.len() - 3,
                        LinkType::Reference => source.rfind("][").unwrap_or(0),
                        _ => continue,
                    };
                    if title.contains('\n') {
                        continue;
                    }
                    let mut attrs =
                        std::collections::BTreeMap::from([("href".to_owned(), dest_url.to_string())]);
                    if !title.is_empty() {
                        attrs.insert("title".to_owned(), title.to_string());
                    }
                    let mut tail = String::new();
                    link_tail(&MarkValue::Attrs(attrs), &mut tail);
                    links.push((range.start + label..end, tail));
                }
                _ => {}
            }
        }
        links
    }

    /// Edits that indent each lazy line of the block covering `range` so
    /// far that it cannot start a block. Written with its full prefix, it
    /// then still continues its paragraph. The block's start event was just
    /// read.
    fn lazy_lines(&self, range: Range<usize>) -> Vec<(Range<usize>, String)> {
        let width = |text: &str| text.len() + 3 * text.matches('\t').count();
        let paragraphs: Vec<usize> = self.events[self.at..]
            .iter()
            .take_while(|(_, at)| at.start < range.end)
            .filter(|(event, _)| matches!(event, Event::Start(Tag::Paragraph)))
            .map(|(_, at)| at.start)
            .collect();
        let mut edits = Vec::new();
        let mut at = range.start;
        for (index, line) in self.src[range.clone()].split('\n').enumerate() {
            let start = at;
            at += line.len() + 1;
            if index == 0 {
                continue;
            }
            let rest = self.strip_quotes(line, 0, &[]);
            let markers = line[..line.len() - rest.len()].matches('>').count();
            let text = rest.trim_start_matches(blank);
            if markers == self.quotes || text.is_empty() || width(&rest[..rest.len() - text.len()]) < 4 {
                continue;
            }
            let Some(&paragraph) = paragraphs.iter().rev().find(|paragraph| **paragraph < start) else {
                continue;
            };
            let head = match self.src[..paragraph].rfind('\n') {
                Some(newline) if newline >= range.start => {
                    let rest = self.strip_quotes(&self.src[newline + 1..paragraph], 0, &[]);
                    let blanks = rest.len() - rest.trim_start_matches(' ').len();
                    &rest[blanks.min(self.indent)..]
                }
                _ => &self.src[range.start..paragraph],
            };
            let column = width(head) + 4 + self.indent;
            let blanks = start + line.len() - rest.len()..start + line.len() - text.len();
            edits.push((blanks, " ".repeat(column)));
        }
        edits
    }

    /// Skip to behind the end of the block whose start event was just read.
    fn skip_block(&mut self) {
        let mut depth = 0usize;
        while let Some((event, _)) = self.events.get(self.at) {
            self.at += 1;
            match event {
                Event::Start(_) => depth += 1,
                Event::End(_) if depth == 0 => break,
                Event::End(_) => depth -= 1,
                _ => {}
            }
        }
    }

    /// The text of a code or HTML block, which the block parser
    /// hands out line by line with the container prefixes removed. The last
    /// line ending is not part of the text.
    fn verbatim(&mut self) -> String {
        let mut text = String::new();
        while let Some((event, _)) = self.events.get(self.at) {
            self.at += 1;
            match event {
                Event::Text(part) | Event::Html(part) => text.push_str(part),
                Event::End(_) => break,
                _ => {}
            }
        }
        if text.ends_with('\n') {
            text.pop();
        }
        text
    }

    /// Whether the item whose start event was just read is a task, and
    /// whether its box is ticked. A tight item has the box first, a loose
    /// one in its first paragraph.
    fn task_marker(&mut self) -> Option<bool> {
        match &self.events[self.at..] {
            [(Event::TaskListMarker(checked), range), ..] => {
                let checked = *checked;
                self.boundary = range.end;
                self.at += 1;
                Some(checked)
            }
            [(Event::Start(Tag::Paragraph), _), (Event::TaskListMarker(checked), _), ..] => Some(*checked),
            _ => None,
        }
    }

    fn list(&mut self, start: Option<u64>, out: &mut Vec<Raw>) {
        let mut first = true;
        while let Some((Event::Start(Tag::Item), range)) = self.events.get(self.at).cloned() {
            self.at += 1;
            // The item starts with up to three blanks, then its marker.
            let item = &self.src[range.clone()];
            let marker = item.trim_start_matches(blank);
            let marker_len = match start {
                Some(_) => marker.bytes().take_while(u8::is_ascii_digit).count() + 1,
                None => 1,
            };
            self.boundary = range.end - marker.len() + marker_len.min(marker.len());
            let after = &marker[marker_len.min(marker.len())..];
            let blanks = after.bytes().take_while(|b| *b == b' ').count();
            let gap = if after.trim_start_matches(blank).starts_with('\n') || blanks > 4 {
                1
            } else {
                blanks.max(1)
            };
            let outer = self.indent;
            self.indent += item.len() - marker.len() + marker_len + gap;
            let checked = self.task_marker();
            let mut children = self.blocks(range.end);
            self.indent = outer;
            self.boundary = range.end;

            let mut item = Raw::source(kind::LIST_ITEM, "");
            if let Some(number) = start {
                item = item.attr(attr::ORDERED, true);
                let follows_ordered = out.last().is_some_and(|last| {
                    last.kind == kind::LIST_ITEM && last.attrs.contains_key(attr::ORDERED)
                });
                if first && (number != 1 || follows_ordered) {
                    item = item.attr(attr::START, number as i64);
                }
            }
            if let Some(checked) = checked {
                item = item.attr(attr::CHECKED, checked);
            }
            // The first paragraph of an item is the item's own text.
            if children.first().is_some_and(|child| child.kind == kind::PARAGRAPH)
                && let RawText::Source(source) = children.remove(0).text
            {
                item.text = RawText::Source(if source == EMPTY { String::new() } else { source });
            }
            item.children = children;
            out.push(item);
            first = false;
        }
        // The end of the list.
        self.at += 1;
    }

    /// The inline source of a heading that covers `range`.
    fn heading(&self, range: Range<usize>, starts: &[usize]) -> String {
        let text = self.src[range.clone()].trim_end_matches('\n');
        let hashes = text.bytes().take_while(|b| *b == b'#').count();
        let atx =
            (1..=6).contains(&hashes) && text[hashes..].chars().next().is_none_or(|c| blank(c) || c == '\n');
        if !atx {
            // A setext heading: every line but the underline.
            let underline = text.rfind('\n').unwrap_or(text.len());
            return self.text_lines(range.start..range.start + underline, starts);
        }
        let line = text[hashes..].trim_matches(blank);
        let open = line.trim_end_matches('#');
        // A closing run of `#` counts only after a blank.
        if open.len() < line.len() && (open.is_empty() || open.ends_with(blank)) {
            open.trim_end_matches(blank).to_owned()
        } else {
            line.to_owned()
        }
    }

    /// Take up to as many quote markers off the start of a line as there
    /// are enclosing quotes. A lazy line has fewer. `at` is where the line
    /// starts in the source and `starts` tells content from markers: no
    /// inline event starts at a marker.
    fn strip_quotes<'s>(&self, mut line: &'s str, mut at: usize, starts: &[usize]) -> &'s str {
        for _ in 0..self.quotes {
            let rest = line.trim_start_matches(blank);
            let marker = at + line.len() - rest.len();
            if !rest.starts_with('>') || starts.contains(&marker) {
                break;
            }
            let rest = &rest[1..];
            let rest = rest.strip_prefix(' ').unwrap_or(rest);
            at += line.len() - rest.len();
            line = rest;
        }
        line
    }

    /// The inline source of a text block that covers `range`: its lines
    /// without the prefixes of the enclosing containers and without blanks
    /// in front. Blanks at the end of the last line go as well.
    fn text_lines(&self, range: Range<usize>, starts: &[usize]) -> String {
        let slice = self.src[range.clone()].trim_end_matches('\n');
        if !slice.contains('\n') {
            return slice.trim_matches(blank).to_owned();
        }
        let mut lines = Vec::new();
        let mut at = range.start;
        for (index, line) in self.src[range].split('\n').enumerate() {
            let stripped = if index == 0 { line } else { self.strip_quotes(line, at, starts) };
            lines.push(stripped.trim_start_matches(blank));
            at += line.len() + 1;
        }
        while lines.last().is_some_and(|line| line.trim_matches(blank).is_empty()) {
            lines.pop();
        }
        let mut text = lines.join("\n");
        text.truncate(text.trim_end_matches(blank).len());
        text
    }

    /// The source of a block that covers `range`, kept as it is except for
    /// the prefixes of the enclosing containers, with the stretches of
    /// source in `edits` replaced.
    fn raw_lines(&self, range: Range<usize>, edits: &[(Range<usize>, String)]) -> String {
        let mut text = String::new();
        let mut at = range.start;
        for (edit, replacement) in edits {
            text.push_str(&self.src[at..edit.start]);
            text.push_str(replacement);
            at = edit.end;
        }
        text.push_str(&self.src[at..range.end]);
        let mut lines = Vec::new();
        for (index, line) in text.split('\n').enumerate() {
            let mut stripped = if index == 0 { line } else { self.strip_quotes(line, 0, &[]) };
            if index > 0 {
                let blanks = stripped.len() - stripped.trim_start_matches(' ').len();
                stripped = &stripped[blanks.min(self.indent)..];
            }
            lines.push(stripped);
        }
        while lines.last().is_some_and(|line| line.trim_matches(blank).is_empty()) {
            lines.pop();
        }
        lines.join("\n")
    }
}

/// Put what stands between an opening and a closing tag of the spelling
/// in [`wrap`] into one block. A tag without its partner stays what it
/// was, an HTML block.
fn pair(blocks: Vec<Raw>) -> Vec<Raw> {
    let is_close =
        |block: &Raw| block.kind == kind::OPAQUE && block.text == RawText::Plain(wrap::CLOSE.into());
    if !blocks.iter().any(is_close) {
        return blocks;
    }
    // The blocks that are open, each with its tag and what it holds so far.
    let mut open: Vec<(wrap::Open, Raw, Vec<Raw>)> = Vec::new();
    let mut out = Vec::new();
    for block in blocks {
        let tag = match &block.text {
            RawText::Plain(text) if block.kind == kind::OPAQUE => wrap::parse_open(text),
            _ => None,
        };
        if let Some(tag) = tag {
            open.push((tag, block, Vec::new()));
            continue;
        }
        let closed = if is_close(&block) { open.pop() } else { None };
        let into =
            |open: &mut Vec<(wrap::Open, Raw, Vec<Raw>)>, out: &mut Vec<Raw>, blocks: Vec<Raw>| match open
                .last_mut()
            {
                Some((_, _, inner)) => inner.extend(blocks),
                None => out.extend(blocks),
            };
        match closed {
            None => into(&mut open, &mut out, vec![block]),
            Some((tag, tag_block, mut inner)) => match wrapped(tag, &mut inner) {
                Some(whole) => into(&mut open, &mut out, vec![Raw { children: inner, ..whole }]),
                // The text it promises is not there.
                None => {
                    inner.insert(0, tag_block);
                    inner.push(block);
                    into(&mut open, &mut out, inner);
                }
            },
        }
    }
    // Opening tags that nothing closed.
    let mut tail = Vec::new();
    while let Some((_, tag_block, mut inner)) = open.pop() {
        inner.insert(0, tag_block);
        inner.append(&mut tail);
        tail = inner;
    }
    out.extend(tail);
    out
}

/// The block an opening tag stands for, without its children. Its text is
/// taken off the front of `inner`.
fn wrapped(tag: wrap::Open, inner: &mut Vec<Raw>) -> Option<Raw> {
    let text = if tag.text {
        let first = inner.first()?;
        let holds_text = matches!(first.kind.as_str(), kind::PARAGRAPH | kind::CODE_BLOCK)
            && first.attrs.is_empty()
            && first.children.is_empty();
        if !holds_text {
            return None;
        }
        inner.remove(0).text
    } else {
        RawText::None
    };
    Some(Raw { kind: tag.kind, attrs: tag.attrs, text, children: Vec::new() })
}

/// The formula of a paragraph that is a math block: `$$` on a line, the
/// formula, and `$$` on a line.
fn math_block(source: &str) -> Option<&str> {
    let inner = source.strip_prefix("$$\n")?;
    match inner.strip_suffix("\n$$") {
        Some(formula) => Some(formula),
        // No line at all between the two.
        None => (inner == "$$").then_some(""),
    }
}

/// The inline source of a table cell: what stands between its pipes,
/// without the blanks around it. In a cell `\|` is a pipe, also inside
/// code, so it is one before the inline parser sees it.
fn cell_source(raw: &str) -> String {
    raw.trim_matches(blank).replace("\\|", "|")
}
