//! The block buffer: the Markdown text of the block under the cursor.

use std::fmt;
use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use folio_markdown::{ConstructKind, ParsedInline, Syntax, attr, parse_plain};
use folio_model::{
    Affinity, AttrValue, BlockId, Doc, Edit, Inline, ModelError, Origin, Position, StickyPosition, TextKind,
    kind,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorError {
    Model(ModelError),
    /// The range is out of bounds or splits a character.
    InvalidRange(Range<usize>),
    /// No block has the caret, so there is no buffer to edit.
    NoFocus,
}

impl fmt::Display for EditorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditorError::Model(error) => error.fmt(f),
            EditorError::InvalidRange(range) => write!(f, "invalid buffer range {range:?}"),
            EditorError::NoFocus => f.write_str("no block has the caret"),
        }
    }
}

impl std::error::Error for EditorError {}

impl From<ModelError> for EditorError {
    fn from(error: ModelError) -> Self {
        EditorError::Model(error)
    }
}

/// What a change to the document did to the buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refresh {
    /// The block is as the buffer last saw it, or no buffer is open.
    Unchanged,
    /// The block changed. The buffer and the selection were rebuilt.
    Rebuilt,
    /// The block no longer exists. The buffer was closed.
    Gone,
}

impl Refresh {
    /// The same, or `Gone` when the buffer had to close for another
    /// reason.
    pub(crate) fn max_gone(self, gone: bool) -> Refresh {
        if gone { Refresh::Gone } else { self }
    }
}

/// A selection in buffer bytes. `anchor` stays put while `head` moves. Both
/// are equal for a caret.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BufferSelection {
    pub anchor: usize,
    pub head: usize,
}

impl BufferSelection {
    pub fn caret(offset: usize) -> Self {
        BufferSelection { anchor: offset, head: offset }
    }

    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
}

/// The inline content of one block as Markdown text, kept in step with the
/// document.
///
/// Local edits change the text, which is parsed and written to the document
/// right away. When anything else changes the block, the buffer is rebuilt
/// from the document. Either way the document holds `parse(text)`. The
/// [`Editor`](crate::Editor) owns the buffer and keeps it in step, so the
/// methods that change it are not public.
pub struct BlockBuffer {
    block: BlockId,
    /// The block takes no marks, as code does. Its text is not Markdown.
    plain: bool,
    /// The level when the block is a heading. The text then starts with
    /// the heading prefix, and editing the prefix changes the level.
    level: Option<u8>,
    /// The inline syntax the text is written in.
    syntax: Syntax,
    text: String,
    parsed: ParsedInline,
    /// The block's stored content when the buffer last read or wrote it.
    seen: Inline,
    selection: BufferSelection,
    /// The selection as sticky positions, to carry it across a rebuild.
    sticky: (StickyPosition, StickyPosition),
}

impl BlockBuffer {
    /// Open a buffer on a block with the caret at `caret`, a position in
    /// the same block.
    pub(crate) fn open(doc: &Doc, caret: &Position, syntax: &Syntax) -> Result<Self, EditorError> {
        let block = caret.block.clone();
        let seen = doc.inline(&block).ok_or_else(|| ModelError::UnknownBlock(block.clone()))?;
        let plain = is_plain(doc, &block);
        let level = heading_level(doc, &block).filter(|_| !plain);
        let text = write(&seen, plain, level, syntax);
        let (_, parsed) = read(&text, plain, level.is_some(), syntax);
        let offset = parsed.map.to_buffer(caret.offset, caret.affinity);
        let selection = BufferSelection::caret(offset);
        let sticky = stick(doc, &block, &parsed, selection)?;
        Ok(BlockBuffer { block, plain, level, syntax: syntax.clone(), text, parsed, seen, selection, sticky })
    }

    pub fn block(&self) -> &BlockId {
        &self.block
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The parse of the current text: content, offset map and constructs.
    pub fn parsed(&self) -> &ParsedInline {
        &self.parsed
    }

    pub fn selection(&self) -> BufferSelection {
        self.selection
    }

    /// Where the content starts: behind the prefix of a heading, at the
    /// start of the text in any other block.
    pub fn content_start(&self) -> usize {
        match self.parsed.constructs.first() {
            Some(construct) if construct.kind == ConstructKind::HeadingPrefix => construct.markers[0].end,
            _ => 0,
        }
    }

    /// The document position of a buffer offset.
    pub fn position(&self, offset: usize) -> Position {
        let (content, affinity) = self.parsed.map.to_content(offset);
        Position::new(self.block.clone(), content, affinity)
    }

    pub(crate) fn set_selection(&mut self, doc: &Doc, selection: BufferSelection) -> Result<(), EditorError> {
        self.check_range(&selection.range())?;
        self.sticky = stick(doc, &self.block, &self.parsed, selection)?;
        self.selection = selection;
        Ok(())
    }

    /// Replace a range of the text and leave the caret behind the inserted
    /// text. This is the one way local typing reaches the document.
    pub(crate) fn replace(
        &mut self,
        doc: &mut Doc,
        range: Range<usize>,
        insert: &str,
    ) -> Result<(), EditorError> {
        self.check_range(&range)?;
        debug_assert_eq!(doc.inline(&self.block).as_ref(), Some(&self.seen), "the buffer is in step");
        let mut text = String::with_capacity(self.text.len() - range.len() + insert.len());
        text.push_str(&self.text[..range.start]);
        text.push_str(insert);
        text.push_str(&self.text[range.end..]);
        let (level, parsed) = read(&text, self.plain, self.level.is_some(), &self.syntax);
        doc.edit(Origin::Local, |edit| {
            edit.set_inline(&self.block, &parsed.content)?;
            if level != self.level {
                set_level(edit, &self.block, level)?;
            }
            Ok::<_, ModelError>(())
        })?;

        self.level = level;
        self.seen = parsed.content.clone();
        self.text = text;
        self.parsed = parsed;
        self.selection = BufferSelection::caret(range.start + insert.len());
        self.sticky = stick(doc, &self.block, &self.parsed, self.selection)?;
        Ok(())
    }

    /// Delete the selection, or the character before the caret.
    pub(crate) fn backspace(&mut self, doc: &mut Doc) -> Result<(), EditorError> {
        let mut range = self.selection.range();
        if range.is_empty() {
            let Some(previous) = previous_boundary(&self.text, range.start) else { return Ok(()) };
            range.start = previous;
        }
        self.replace(doc, range, "")
    }

    /// Delete the selection, or the character behind the caret.
    pub(crate) fn delete(&mut self, doc: &mut Doc) -> Result<(), EditorError> {
        let mut range = self.selection.range();
        if range.is_empty() {
            let Some(next) = next_boundary(&self.text, range.end) else { return Ok(()) };
            range.end = next;
        }
        self.replace(doc, range, "")
    }

    /// Catch up with the document after something other than this buffer
    /// changed it.
    pub(crate) fn refresh(&mut self, doc: &Doc) -> Refresh {
        let Some(now) = doc.inline(&self.block) else { return Refresh::Gone };
        // Another replica may also have changed what kind of block this
        // is, and with it whether its text is Markdown.
        let plain = is_plain(doc, &self.block);
        let level = heading_level(doc, &self.block).filter(|_| !plain);
        if now == self.seen && plain == self.plain && level == self.level {
            return Refresh::Unchanged;
        }
        self.plain = plain;
        self.level = level;
        // The sticky positions already moved with the remote edits.
        let anchor = doc.resolve(&self.sticky.0);
        let head = doc.resolve(&self.sticky.1);

        self.text = write(&now, self.plain, self.level, &self.syntax);
        self.parsed = read(&self.text, self.plain, self.level.is_some(), &self.syntax).1;
        self.seen = now;
        let to_buffer = |position: Option<Position>| match position {
            Some(position) => self.parsed.map.to_buffer(position.offset, position.affinity),
            None => self.text.len(),
        };
        self.selection = BufferSelection { anchor: to_buffer(anchor), head: to_buffer(head) };
        if let Ok(sticky) = stick(doc, &self.block, &self.parsed, self.selection) {
            self.sticky = sticky;
        }
        Refresh::Rebuilt
    }

    fn check_range(&self, range: &Range<usize>) -> Result<(), EditorError> {
        let valid = range.start <= range.end
            && self.text.is_char_boundary(range.start)
            && self.text.is_char_boundary(range.end);
        if valid { Ok(()) } else { Err(EditorError::InvalidRange(range.clone())) }
    }
}

/// The start of the grapheme cluster that ends at `at`: what a person
/// sees as the character in front of the caret. An emoji with a skin tone
/// or a letter with a combining accent is one.
pub(crate) fn previous_boundary(text: &str, at: usize) -> Option<usize> {
    text[..at].grapheme_indices(true).next_back().map(|(start, _)| start)
}

/// The end of the grapheme cluster that starts at `at`.
pub(crate) fn next_boundary(text: &str, at: usize) -> Option<usize> {
    text[at..].graphemes(true).next().map(|cluster| at + cluster.len())
}

fn is_plain(doc: &Doc, block: &BlockId) -> bool {
    let kind = doc.kind(block).unwrap_or_default();
    doc.schema().spec(&kind).text != TextKind::Rich
}

/// The level of a heading, or `None` for any other block.
fn heading_level(doc: &Doc, block: &BlockId) -> Option<u8> {
    if doc.kind(block)? != kind::HEADING {
        return None;
    }
    let level = match doc.attr(block, attr::LEVEL) {
        Some(AttrValue::Int(level)) => level,
        _ => 1,
    };
    Some(level.clamp(1, 6) as u8)
}

pub(crate) fn write(content: &Inline, plain: bool, level: Option<u8>, syntax: &Syntax) -> String {
    match level {
        _ if plain => content.plain_text(),
        Some(level) => syntax.serialize_heading(level, content),
        None => syntax.serialize_inline(content),
    }
}

/// Parse the text of a block. A heading's text also says its level, and
/// `None` when the prefix is gone and the heading is a paragraph now.
pub(crate) fn read(text: &str, plain: bool, heading: bool, syntax: &Syntax) -> (Option<u8>, ParsedInline) {
    if plain {
        return (None, parse_plain(text));
    }
    if heading && let Some((level, parsed)) = syntax.parse_heading(text) {
        return (Some(level), parsed);
    }
    (None, syntax.parse_inline(text))
}

fn set_level(edit: &mut Edit<'_>, block: &BlockId, level: Option<u8>) -> Result<(), ModelError> {
    match level {
        Some(level) => edit.set_attr(block, attr::LEVEL, Some(AttrValue::Int(level.into()))),
        None => {
            edit.set_kind(block, kind::PARAGRAPH)?;
            edit.set_attr(block, attr::LEVEL, None)
        }
    }
}

fn stick(
    doc: &Doc,
    block: &BlockId,
    parsed: &ParsedInline,
    selection: BufferSelection,
) -> Result<(StickyPosition, StickyPosition), EditorError> {
    let stick = |offset: usize, other: usize| {
        let (content, affinity) = parsed.map.to_content(offset);
        // The ends of a range hold on to what lies between them, so the
        // selection stays around its text when markers appear next to it.
        let affinity = match offset.cmp(&other) {
            std::cmp::Ordering::Less => Affinity::After,
            std::cmp::Ordering::Greater => Affinity::Before,
            std::cmp::Ordering::Equal => affinity,
        };
        doc.stick(&Position::new(block.clone(), content, affinity))
    };
    Ok((stick(selection.anchor, selection.head)?, stick(selection.head, selection.anchor)?))
}
