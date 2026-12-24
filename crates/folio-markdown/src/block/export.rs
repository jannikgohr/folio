//! Blocks to Markdown, in one fixed style.
//!
//! The text of a block is checked against the importer while it is
//! written, see [`Shape`]. [`export_checked`] then reads the whole file
//! back and compares, which is what a save relies on.

use std::fmt;

use folio_model::{AttrValue, Block, Inline, kind};

use super::import::{Raw, RawText, import_raw};
use super::{EMPTY, attr, wrap};
use crate::inline::serialize::{Shape, serialize_text};
use crate::inline::syntax::Syntax;

/// Write blocks as a Markdown file. The result always imports, and for
/// almost any blocks it imports to the same blocks, see [`export_checked`].
pub fn export(blocks: &[Block]) -> String {
    Syntax::standard_ref().export(blocks)
}

impl Syntax {
    /// Write blocks as a Markdown file with this inline syntax, see
    /// [`export`].
    pub fn export(&self, blocks: &[Block]) -> String {
        export_with(blocks, self)
    }

    /// Write blocks as a Markdown file and make sure the file reads back
    /// as the same blocks, see [`export_checked`].
    pub fn export_checked(&self, blocks: &[Block]) -> Result<String, ExportError> {
        let markdown = self.export(blocks);
        match first_difference(&canonical(blocks), &self.import(&markdown)) {
            Some(path) => Err(ExportError { path }),
            None => Ok(markdown),
        }
    }
}

fn export_with(blocks: &[Block], syntax: &Syntax) -> String {
    let mut lines = Vec::new();
    write_blocks(&canonical(blocks), true, syntax, &mut lines);
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// The export does not read back as the blocks it was made from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportError {
    /// The first block that differs: child indexes from the root down.
    pub path: Vec<usize>,
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the block at {:?} does not survive as Markdown", self.path)
    }
}

impl std::error::Error for ExportError {}

/// Write blocks as a Markdown file and make sure the file reads back as
/// the same blocks, compared in their [`canonical`] form.
pub fn export_checked(blocks: &[Block]) -> Result<String, ExportError> {
    Syntax::standard_ref().export_checked(blocks)
}

fn first_difference(expected: &[Block], actual: &[Block]) -> Option<Vec<usize>> {
    for (index, block) in expected.iter().enumerate() {
        let Some(other) = actual.get(index) else { return Some(vec![index]) };
        if (&block.kind, &block.attrs, &block.text) != (&other.kind, &other.attrs, &other.text) {
            return Some(vec![index]);
        }
        if let Some(mut path) = first_difference(&block.children, &other.children) {
            path.insert(0, index);
            return Some(path);
        }
    }
    (actual.len() > expected.len()).then(|| vec![expected.len()])
}

/// The largest number a list item can carry in CommonMark.
const MAX_NUMBER: i64 = 999_999_999;

/// Bring the attributes Markdown carries into the one form the importer
/// produces. Different values with the same meaning become equal: a
/// heading without a level is level 1, and a list that starts at 1 says
/// nothing about its start. Everything else stays as it is.
pub fn canonical(blocks: &[Block]) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::with_capacity(blocks.len());
    for block in blocks {
        let mut block = Block {
            kind: block.kind.clone(),
            attrs: block.attrs.clone(),
            text: block.text.clone(),
            children: canonical(&block.children),
        };
        match block.kind.as_str() {
            kind::HEADING => {
                block.attrs.insert(attr::LEVEL.to_owned(), AttrValue::Int(level(&block) as i64));
            }
            kind::LIST_ITEM => {
                let ordered = is_ordered(&block);
                let start = start(&block);
                // An item in the spelling for other blocks is no part of
                // a list in the file.
                let after_ordered = out.last().is_some_and(|last| is_ordered(last) && native(last, false));
                block.attrs.remove(attr::ORDERED);
                block.attrs.remove(attr::START);
                if ordered {
                    block.attrs.insert(attr::ORDERED.to_owned(), AttrValue::Bool(true));
                    if let Some(start) = start.filter(|start| *start != 1 || after_ordered) {
                        block.attrs.insert(attr::START.to_owned(), AttrValue::Int(start));
                    }
                }
            }
            kind::CODE_BLOCK if info(&block).is_empty() => {
                block.attrs.remove(attr::INFO);
            }
            kind::TABLE => {
                // Every row has as many cells as the widest one.
                let columns = columns(&block);
                for row in &mut block.children {
                    while row.kind == kind::TABLE_ROW && row.children.len() < columns {
                        row.children.push(Block::new(kind::TABLE_CELL));
                    }
                }
                let align = alignment(&block, columns);
                block.attrs.remove(attr::ALIGN);
                if align.chars().any(|c| c != '-') {
                    block.attrs.insert(attr::ALIGN.to_owned(), AttrValue::Str(align));
                }
            }
            _ => {}
        }
        out.push(block);
    }
    out
}

fn level(block: &Block) -> usize {
    match block.attrs.get(attr::LEVEL) {
        Some(AttrValue::Int(level)) => (*level).clamp(1, 6) as usize,
        _ => 1,
    }
}

fn is_ordered(block: &Block) -> bool {
    block.kind == kind::LIST_ITEM && block.attrs.get(attr::ORDERED) == Some(&AttrValue::Bool(true))
}

/// The number an ordered item starts a new list with, if it says so.
fn start(block: &Block) -> Option<i64> {
    match block.attrs.get(attr::START) {
        Some(AttrValue::Int(start)) if is_ordered(block) => Some((*start).clamp(0, MAX_NUMBER)),
        _ => None,
    }
}

fn checked(block: &Block) -> Option<bool> {
    match block.attrs.get(attr::CHECKED) {
        Some(AttrValue::Bool(checked)) => Some(*checked),
        _ => None,
    }
}

fn info(block: &Block) -> &str {
    match block.attrs.get(attr::INFO) {
        Some(AttrValue::Str(info)) => info,
        _ => "",
    }
}

/// How many columns a table has: the cells of its widest row.
fn columns(table: &Block) -> usize {
    table.children.iter().map(|row| row.children.len()).max().unwrap_or(0)
}

/// The alignment of each column as one letter, `-` where none is set.
fn alignment(table: &Block, columns: usize) -> String {
    let set = match table.attrs.get(attr::ALIGN) {
        Some(AttrValue::Str(align)) => align.as_str(),
        _ => "",
    };
    let known = set.chars().map(|c| if "lcr".contains(c) { c } else { '-' });
    known.chain(std::iter::repeat('-')).take(columns).collect()
}

/// The numbering of the ordered list being written.
struct Numbering {
    number: i64,
    delimiter: char,
}

/// Whether Markdown has syntax for this block: for its kind, for each of
/// its attributes, and for text and children where it has them. `first`
/// says that the block opens the file.
fn native(block: &Block, first: bool) -> bool {
    let only = |keys: &[&str]| block.attrs.keys().all(|key| keys.contains(&key.as_str()));
    let leaf = block.children.is_empty();
    let plain = || Inline::plain(&block.text.plain_text()) == block.text;
    let alone = |markdown: &str, kind: &str| {
        let expected = Raw { text: RawText::Plain(block.text.plain_text()), ..Raw::source(kind, "") };
        plain() && reads_as(markdown, &expected)
    };
    match block.kind.as_str() {
        kind::PARAGRAPH => only(&[]) && leaf,
        kind::HEADING => only(&[attr::LEVEL]) && leaf,
        kind::LIST_ITEM => {
            only(&[attr::ORDERED, attr::START, attr::CHECKED])
                && matches!(block.attrs.get(attr::CHECKED), None | Some(AttrValue::Bool(_)))
        }
        kind::QUOTE => only(&[]) && block.text.is_empty(),
        kind::CODE_BLOCK => {
            let info = match block.attrs.get(attr::INFO) {
                Some(AttrValue::Str(info)) => {
                    !info.contains(['\n', '\r']) && info.trim_matches([' ', '\t', '\x0b', '\x0c']) == info
                }
                _ => true,
            };
            only(&[attr::INFO]) && leaf && info && plain() && !block.text.plain_text().contains('\r')
        }
        kind::DIVIDER => only(&[]) && leaf && block.text.is_empty(),
        // A formula whose lines the block parser reads as something else,
        // such as a list, has to go between tags.
        kind::MATH => {
            only(&[]) && leaf && alone(&math_lines(&block.text.plain_text()).join("\n"), kind::MATH)
        }
        kind::TABLE => {
            let bare = |block: &Block, kind: &str| block.kind == kind && block.attrs.is_empty();
            only(&[attr::ALIGN])
                && block.text.is_empty()
                && columns(block) > 0
                && block.children.iter().all(|row| {
                    bare(row, kind::TABLE_ROW)
                        && row.text.is_empty()
                        && row
                            .children
                            .iter()
                            .all(|cell| bare(cell, kind::TABLE_CELL) && cell.children.is_empty())
                })
        }
        kind::FRONTMATTER => {
            first
                && only(&[])
                && leaf
                && alone(&format!("---\n{}\n---\n", block.text.plain_text()), kind::FRONTMATTER)
        }
        // An opaque block is Markdown source, as long as that source still
        // reads as one block that Folio does not model.
        kind::OPAQUE => {
            let source = block.text.plain_text();
            only(&[])
                && leaf
                && source != wrap::CLOSE
                && wrap::parse_open(&source).is_none()
                && alone(&source, kind::OPAQUE)
        }
        _ => false,
    }
}

fn write_blocks(blocks: &[Block], root: bool, syntax: &Syntax, out: &mut Vec<String>) {
    let mut numbering: Option<Numbering> = None;
    let mut previous: Option<(&Block, bool)> = None;
    for (index, block) in blocks.iter().enumerate() {
        let native = native(block, root && index == 0);
        let is_item = native && block.kind == kind::LIST_ITEM;
        numbering = match (native && is_ordered(block), numbering) {
            (true, Some(numbering)) => Some(match start(block) {
                // Two numbered lists in a row are told apart by their
                // delimiter.
                Some(number) => {
                    Numbering { number, delimiter: if numbering.delimiter == '.' { ')' } else { '.' } }
                }
                None => Numbering { number: (numbering.number + 1).min(MAX_NUMBER), ..numbering },
            }),
            (true, None) => Some(Numbering { number: start(block).unwrap_or(1), delimiter: '.' }),
            (false, _) => None,
        };
        // Items of one list follow each other directly. Everything else is
        // set apart by an empty line.
        let same_list = is_item
            && previous.is_some_and(|(previous, native)| {
                native
                    && previous.kind == kind::LIST_ITEM
                    && is_ordered(previous) == is_ordered(block)
                    && start(block).is_none()
            });
        if previous.is_some() && !same_list {
            out.push(String::new());
        }
        if native {
            write_block(block, numbering.as_ref(), syntax, out);
        } else {
            write_wrapped(block, syntax, out);
        }
        previous = Some((block, native));
    }
}

/// Write a block in the spelling of [`wrap`].
fn write_wrapped(block: &Block, syntax: &Syntax, out: &mut Vec<String>) {
    let Some(open) = wrap::open_tag(block) else {
        // No spelling at all. The check after the export reports it.
        out.extend(block.text.plain_text().split('\n').map(str::to_owned));
        return;
    };
    out.push(open);
    out.push(String::new());
    if !block.text.is_empty() {
        // Plain text of several lines reads best as it is. Everything
        // else is a paragraph.
        let plain = block.text.plain_text();
        let as_code = plain.contains('\n')
            && !plain.chars().any(|c| c.is_control() && c != '\n')
            && Inline::plain(&plain) == block.text;
        let kind = if as_code { kind::CODE_BLOCK } else { kind::PARAGRAPH };
        write_block(&Block::new(kind).text(block.text.clone()), None, syntax, out);
        out.push(String::new());
    }
    if !block.children.is_empty() {
        write_blocks(&block.children, false, syntax, out);
        out.push(String::new());
    }
    out.push(wrap::CLOSE.to_owned());
}

fn indent(lines: Vec<String>, first: &str, rest: &str, out: &mut Vec<String>) {
    for (index, line) in lines.into_iter().enumerate() {
        let prefix = if index == 0 { first } else { rest };
        out.push(if line.is_empty() { prefix.trim_end().to_owned() } else { format!("{prefix}{line}") });
    }
}

fn write_block(block: &Block, numbering: Option<&Numbering>, syntax: &Syntax, out: &mut Vec<String>) {
    match block.kind.as_str() {
        kind::PARAGRAPH => {
            if block.text.is_empty() {
                out.push(EMPTY.to_owned());
            } else {
                let fits = |text: &str| reads_as(text, &Raw::source(kind::PARAGRAPH, text));
                out.extend(text(&block.text, &fits, false, syntax).split('\n').map(str::to_owned));
            }
        }
        kind::HEADING => {
            let fits = |text: &str| {
                reads_as(&format!("# {text}"), &Raw::source(kind::HEADING, text).attr(attr::LEVEL, 1))
            };
            let mut line = "#".repeat(level(block));
            if !block.text.is_empty() {
                line.push(' ');
                line.push_str(&text(&block.text, &fits, true, syntax));
            }
            out.push(line);
        }
        kind::LIST_ITEM => write_item(block, numbering, syntax, out),
        kind::QUOTE => {
            let mut lines = Vec::new();
            write_blocks(&block.children, false, syntax, &mut lines);
            if lines.is_empty() {
                lines.push(String::new());
            }
            for line in lines {
                out.push(if line.is_empty() { ">".to_owned() } else { format!("> {line}") });
            }
        }
        kind::CODE_BLOCK => {
            let code = block.text.plain_text();
            let info = info(block);
            // A backtick fence cannot have a backtick in its info string.
            let fence_char = if info.contains('`') { '~' } else { '`' };
            let fence = fence_char.to_string().repeat(longest_run(&code, fence_char).max(2) + 1);
            out.push(format!("{fence}{info}"));
            if !code.is_empty() {
                out.extend(code.split('\n').map(str::to_owned));
            }
            out.push(fence);
        }
        kind::DIVIDER => out.push("---".to_owned()),
        kind::MATH => out.extend(math_lines(&block.text.plain_text())),
        kind::TABLE => {
            let columns = columns(block).max(1);
            let line = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
            for (index, row) in block.children.iter().enumerate() {
                let mut cells: Vec<String> =
                    row.children.iter().map(|cell| cell_text(&cell.text, syntax)).collect();
                cells.resize(columns, String::new());
                out.push(line(cells));
                if index == 0 {
                    // The line below the head says how the columns align.
                    let rule = |c: char| match c {
                        'l' => ":---",
                        'c' => ":---:",
                        'r' => "---:",
                        _ => "---",
                    };
                    out.push(line(alignment(block, columns).chars().map(|c| rule(c).to_owned()).collect()));
                }
            }
        }
        kind::FRONTMATTER => {
            out.push("---".to_owned());
            out.extend(block.text.plain_text().split('\n').map(str::to_owned));
            out.push("---".to_owned());
        }
        // An opaque block is Markdown source.
        _ => out.extend(block.text.plain_text().split('\n').map(str::to_owned)),
    }
}

fn write_item(block: &Block, numbering: Option<&Numbering>, syntax: &Syntax, out: &mut Vec<String>) {
    let marker = match numbering {
        Some(numbering) => format!("{}{} ", numbering.number, numbering.delimiter),
        None => "- ".to_owned(),
    };
    let rest = " ".repeat(marker.len());
    let task = match checked(block) {
        Some(false) => "[ ] ",
        Some(true) => "[x] ",
        None => "",
    };
    let own = if !block.text.is_empty() {
        let mut expected = Raw::source(kind::LIST_ITEM, "");
        if let Some(checked) = checked(block) {
            expected = expected.attr(attr::CHECKED, checked);
        }
        let fits = |text: &str| {
            let expected = Raw { text: RawText::Source(text.to_owned()), ..expected.clone() };
            reads_as(&format!("- {task}{}", text.replace('\n', "\n  ")), &expected)
        };
        text(&block.text, &fits, false, syntax)
    } else {
        // An item without text gets the mark for no text. A bare `-` would
        // do in most places, but an item cannot start with an empty line
        // and go on below it, a task needs something behind its box, and
        // the block parser ends the wrong list after a bare `-` that closes
        // a loose list inside a quote.
        EMPTY.to_owned()
    };
    let lines = own.split('\n').map(str::to_owned).collect();
    indent(lines, &format!("{marker}{task}"), &rest, out);

    let Some(first) = block.children.first() else { return };
    // A list may follow the item's text directly when its first item can
    // interrupt a paragraph: it has text and is a bullet or number 1.
    // After text with a pipe, a line of dashes, colons and pipes is the
    // second line of a table, also behind a list marker and with more
    // lines below.
    let first_text = first.text.plain_text();
    let first_line = first_text.split('\n').next().unwrap_or_default();
    let table = own.contains('|') && first_line.chars().all(|c| "-:| \t".contains(c));
    let tight = !block.text.is_empty()
        && !table
        && first.kind == kind::LIST_ITEM
        && native(first, false)
        && !first.text.is_empty()
        && (!is_ordered(first) || start(first).unwrap_or(1) == 1);
    if !tight {
        out.push(String::new());
    }
    let mut lines = Vec::new();
    write_blocks(&block.children, false, syntax, &mut lines);
    indent(lines, &rest, &rest, out);
}

fn text(content: &Inline, fits: &dyn Fn(&str) -> bool, single_line: bool, syntax: &Syntax) -> String {
    serialize_text(content, &Shape { fits, single_line }, syntax)
}

/// A math block as lines: `$$`, the formula and `$$`.
fn math_lines(formula: &str) -> Vec<String> {
    let mut lines = vec!["$$".to_owned()];
    if !formula.is_empty() {
        lines.extend(formula.split('\n').map(str::to_owned));
    }
    lines.push("$$".to_owned());
    lines
}

/// The text of a table cell: one line, with every pipe escaped.
fn cell_text(content: &Inline, syntax: &Syntax) -> String {
    let fits = |text: &str| {
        let cell = Raw::source(kind::TABLE_CELL, text);
        let row = Raw { children: vec![cell], ..Raw::source(kind::TABLE_ROW, "") };
        let row = Raw { text: RawText::None, ..row };
        let table = Raw { children: vec![row], text: RawText::None, ..Raw::source(kind::TABLE, "") };
        reads_as(&format!("| {} |\n| --- |", text.replace('|', "\\|")), &table)
    };
    text(content, &fits, true, syntax).replace('|', "\\|")
}

/// Whether `markdown` imports as exactly this one block.
fn reads_as(markdown: &str, expected: &Raw) -> bool {
    let (blocks, refs) = import_raw(markdown);
    refs.is_empty() && blocks.len() == 1 && &blocks[0] == expected
}

fn longest_run(text: &str, c: char) -> usize {
    let (mut longest, mut run) = (0, 0);
    for other in text.chars() {
        run = if other == c { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    longest
}
