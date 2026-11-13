//! Blocks to Markdown, in one fixed style.
//!
//! The text of a block is checked against the importer while it is
//! written, see [`Shape`]. [`export_checked`] then reads the whole file
//! back and compares, which is what a save relies on.

use std::fmt;

use folio_model::{AttrValue, Block, Inline, kind};

use super::import::{Raw, import, import_raw};
use super::{EMPTY, attr};
use crate::inline::serialize::{Shape, serialize_text};

/// Write blocks as a Markdown file. The result always imports, and for
/// blocks Markdown can hold it imports to the same blocks. Use
/// [`export_checked`] to know which of the two it is.
pub fn export(blocks: &[Block]) -> String {
    let mut lines = Vec::new();
    write_blocks(blocks, &mut lines);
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
    let markdown = export(blocks);
    match first_difference(&canonical(blocks), &import(&markdown)) {
        Some(path) => Err(ExportError { path }),
        None => Ok(markdown),
    }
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
        let mut block = Block { children: canonical(&block.children), ..block.clone() };
        match block.kind.as_str() {
            kind::HEADING => {
                block.attrs.insert(attr::LEVEL.to_owned(), AttrValue::Int(level(&block) as i64));
            }
            kind::LIST_ITEM => {
                let ordered = is_ordered(&block);
                let start = start(&block);
                let after_ordered = out.last().is_some_and(is_ordered);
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

/// The numbering of the ordered list being written.
struct Numbering {
    number: i64,
    delimiter: char,
}

fn write_blocks(blocks: &[Block], out: &mut Vec<String>) {
    let mut numbering: Option<Numbering> = None;
    for (index, block) in blocks.iter().enumerate() {
        let previous = index.checked_sub(1).map(|index| &blocks[index]);
        let is_item = block.kind == kind::LIST_ITEM;
        numbering = match (is_ordered(block), numbering) {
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
            && previous.is_some_and(|previous| {
                previous.kind == kind::LIST_ITEM
                    && is_ordered(previous) == is_ordered(block)
                    && start(block).is_none()
            });
        if previous.is_some() && !same_list {
            out.push(String::new());
        }
        write_block(block, numbering.as_ref(), out);
    }
}

fn indent(lines: Vec<String>, first: &str, rest: &str, out: &mut Vec<String>) {
    for (index, line) in lines.into_iter().enumerate() {
        let prefix = if index == 0 { first } else { rest };
        out.push(if line.is_empty() { prefix.trim_end().to_owned() } else { format!("{prefix}{line}") });
    }
}

fn write_block(block: &Block, numbering: Option<&Numbering>, out: &mut Vec<String>) {
    match block.kind.as_str() {
        kind::PARAGRAPH => {
            if block.text.is_empty() {
                out.push(EMPTY.to_owned());
            } else {
                let fits = |text: &str| reads_as(text, &Raw::source(kind::PARAGRAPH, text));
                out.extend(text(&block.text, &fits, false).split('\n').map(str::to_owned));
            }
        }
        kind::HEADING => {
            let fits = |text: &str| {
                reads_as(&format!("# {text}"), &Raw::source(kind::HEADING, text).attr(attr::LEVEL, 1))
            };
            let mut line = "#".repeat(level(block));
            if !block.text.is_empty() {
                line.push(' ');
                line.push_str(&text(&block.text, &fits, true));
            }
            out.push(line);
        }
        kind::LIST_ITEM => write_item(block, numbering, out),
        kind::QUOTE => {
            let mut lines = Vec::new();
            write_blocks(&block.children, &mut lines);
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
        kind::FRONTMATTER => {
            out.push("---".to_owned());
            out.extend(block.text.plain_text().split('\n').map(str::to_owned));
            out.push("---".to_owned());
        }
        // An opaque block is Markdown source. A kind this build does not
        // know has no spelling, and the check after the export reports it.
        _ => out.extend(block.text.plain_text().split('\n').map(str::to_owned)),
    }
}

fn write_item(block: &Block, numbering: Option<&Numbering>, out: &mut Vec<String>) {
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
            let expected = Raw { text: super::import::RawText::Source(text.to_owned()), ..expected.clone() };
            reads_as(&format!("- {task}{}", text.replace('\n', "\n  ")), &expected)
        };
        text(&block.text, &fits, false)
    } else if !task.is_empty() || !block.children.is_empty() {
        // An item cannot start with an empty line and go on below it, and a
        // task needs something behind its box.
        EMPTY.to_owned()
    } else {
        String::new()
    };
    let lines = own.split('\n').map(str::to_owned).collect();
    indent(lines, &format!("{marker}{task}"), &rest, out);

    let Some(first) = block.children.first() else { return };
    // A list may follow the item's text directly when its first item can
    // interrupt a paragraph: it has text and is a bullet or number 1.
    let tight = !block.text.is_empty()
        && first.kind == kind::LIST_ITEM
        && !first.text.is_empty()
        && (!is_ordered(first) || start(first).unwrap_or(1) == 1);
    if !tight {
        out.push(String::new());
    }
    let mut lines = Vec::new();
    write_blocks(&block.children, &mut lines);
    indent(lines, &rest, &rest, out);
}

fn text(content: &Inline, fits: &dyn Fn(&str) -> bool, single_line: bool) -> String {
    serialize_text(content, &Shape { fits, single_line })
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
