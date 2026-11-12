//! The block buffer: the Markdown text of the block under the cursor.

use std::fmt;
use std::ops::Range;

use folio_markdown::{ParsedInline, parse_inline, serialize_inline};
use folio_model::{BlockId, Doc, Inline, ModelError, Origin, Position, StickyPosition};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorError {
    Model(ModelError),
    /// The range is out of bounds or splits a character.
    InvalidRange(Range<usize>),
    /// The block changed underneath the buffer. Call
    /// [`BlockBuffer::refresh`] and compute the edit again.
    Stale,
}

impl fmt::Display for EditorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditorError::Model(error) => error.fmt(f),
            EditorError::InvalidRange(range) => write!(f, "invalid buffer range {range:?}"),
            EditorError::Stale => f.write_str("the block changed since the buffer last looked"),
        }
    }
}

impl std::error::Error for EditorError {}

impl From<ModelError> for EditorError {
    fn from(error: ModelError) -> Self {
        EditorError::Model(error)
    }
}

/// What [`BlockBuffer::refresh`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refresh {
    /// The block is as the buffer last saw it.
    Unchanged,
    /// The block changed. The buffer and the selection were rebuilt.
    Rebuilt,
    /// The block no longer exists. The buffer is dead.
    Gone,
}

/// A selection in buffer bytes. `anchor` stays put while `head` moves. Both
/// are equal for a caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
/// right away, so the document always holds `parse(text)`. After a remote
/// update the host calls [`refresh`](Self::refresh), which rebuilds the
/// text when the block changed.
pub struct BlockBuffer {
    block: BlockId,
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
    pub fn open(doc: &Doc, caret: &Position) -> Result<Self, EditorError> {
        let block = caret.block.clone();
        let seen = doc.inline(&block).ok_or_else(|| ModelError::UnknownBlock(block.clone()))?;
        let text = serialize_inline(&seen);
        let parsed = parse_inline(&text);
        let offset = parsed.map.to_buffer(caret.offset, caret.affinity);
        let selection = BufferSelection::caret(offset);
        let sticky = stick(doc, &block, &parsed, selection)?;
        Ok(BlockBuffer { block, text, parsed, seen, selection, sticky })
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

    /// The document position of a buffer offset.
    pub fn position(&self, offset: usize) -> Position {
        let (content, affinity) = self.parsed.map.to_content(offset);
        Position::new(self.block.clone(), content, affinity)
    }

    pub fn set_selection(&mut self, doc: &Doc, selection: BufferSelection) -> Result<(), EditorError> {
        self.check_range(&selection.range())?;
        self.sticky = stick(doc, &self.block, &self.parsed, selection)?;
        self.selection = selection;
        Ok(())
    }

    /// Replace a range of the text and leave the caret behind the inserted
    /// text. This is the one way local typing reaches the document.
    pub fn replace(&mut self, doc: &Doc, range: Range<usize>, insert: &str) -> Result<(), EditorError> {
        self.check_range(&range)?;
        if doc.inline(&self.block).as_ref() != Some(&self.seen) {
            return Err(EditorError::Stale);
        }
        let mut text = String::with_capacity(self.text.len() - range.len() + insert.len());
        text.push_str(&self.text[..range.start]);
        text.push_str(insert);
        text.push_str(&self.text[range.end..]);
        let parsed = parse_inline(&text);
        doc.edit(Origin::Local, |edit| edit.set_inline(&self.block, &parsed.content))?;

        self.seen = parsed.content.clone();
        self.text = text;
        self.parsed = parsed;
        self.selection = BufferSelection::caret(range.start + insert.len());
        self.sticky = stick(doc, &self.block, &self.parsed, self.selection)?;
        Ok(())
    }

    /// Type text over the selection.
    pub fn insert(&mut self, doc: &Doc, text: &str) -> Result<(), EditorError> {
        self.replace(doc, self.selection.range(), text)
    }

    /// Delete the selection, or the character before the caret.
    pub fn backspace(&mut self, doc: &Doc) -> Result<(), EditorError> {
        let mut range = self.selection.range();
        if range.is_empty() {
            // Grapheme clusters arrive with the text input slice.
            let Some(previous) = self.text[..range.start].chars().next_back() else { return Ok(()) };
            range.start -= previous.len_utf8();
        }
        self.replace(doc, range, "")
    }

    /// Catch up with the document after a remote update.
    pub fn refresh(&mut self, doc: &Doc) -> Refresh {
        let Some(now) = doc.inline(&self.block) else { return Refresh::Gone };
        if now == self.seen {
            return Refresh::Unchanged;
        }
        // The sticky positions already moved with the remote edits.
        let anchor = doc.resolve(&self.sticky.0);
        let head = doc.resolve(&self.sticky.1);

        self.text = serialize_inline(&now);
        self.parsed = parse_inline(&self.text);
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

fn stick(
    doc: &Doc,
    block: &BlockId,
    parsed: &ParsedInline,
    selection: BufferSelection,
) -> Result<(StickyPosition, StickyPosition), EditorError> {
    let stick = |offset: usize| {
        let (content, affinity) = parsed.map.to_content(offset);
        doc.stick(&Position::new(block.clone(), content, affinity))
    };
    Ok((stick(selection.anchor)?, stick(selection.head)?))
}
