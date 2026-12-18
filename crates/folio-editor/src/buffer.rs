//! The block buffer: the Markdown text of the block under the cursor.

use std::fmt;
use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use folio_markdown::{
    ConstructKind, Fence, ParsedInline, Syntax, attr, parse_divider, parse_fenced, parse_plain,
    serialize_fenced,
};
use folio_model::{
    Affinity, AttrValue, BlockId, Children, Doc, Edit, Inline, ModelError, NewBlock, Origin, Parent,
    Position, StickyPosition, TextKind, kind,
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

/// What the text of a block says besides its content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    /// Markdown. A paragraph whose text is a whole fenced block, a
    /// divider's line or a heading becomes that block.
    Paragraph,
    /// Markdown in any other block, such as a list item or a cell.
    Text,
    /// Markdown behind the prefix of a heading of this level.
    Heading(u8),
    /// Plain text between fences, as in code and math.
    Fenced(Fence),
    /// The line of a divider, which stands for no text.
    Divider,
    /// Plain text, as in frontmatter.
    Plain,
    /// No text, in a block that holds blocks and has none yet, such as an
    /// empty quote. Text goes into a new block inside it.
    Empty,
}

impl Shape {
    pub(crate) fn of(doc: &Doc, block: &BlockId) -> Shape {
        let kind = doc.kind(block).unwrap_or_default();
        let spec = doc.schema().spec(&kind);
        let rich = spec.text == TextKind::Rich;
        match kind.as_str() {
            kind::CODE_BLOCK => {
                let info = match doc.attr(block, attr::INFO) {
                    Some(AttrValue::Str(info)) => info,
                    _ => String::new(),
                };
                Shape::Fenced(Fence::Code(info))
            }
            kind::MATH => Shape::Fenced(Fence::Math),
            kind::DIVIDER => Shape::Divider,
            _ if spec.text == TextKind::None => Shape::Empty,
            _ if !rich => Shape::Plain,
            kind::HEADING => Shape::Heading(heading_level(doc, block)),
            kind::PARAGRAPH => Shape::Paragraph,
            _ => Shape::Text,
        }
    }

    fn kind(&self) -> Option<&'static str> {
        match self {
            Shape::Paragraph => Some(kind::PARAGRAPH),
            Shape::Heading(_) => Some(kind::HEADING),
            Shape::Fenced(Fence::Code(_)) => Some(kind::CODE_BLOCK),
            Shape::Fenced(Fence::Math) => Some(kind::MATH),
            Shape::Divider => Some(kind::DIVIDER),
            Shape::Text | Shape::Plain | Shape::Empty => None,
        }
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
    /// What the text says besides the content. Editing a heading's prefix
    /// or a fence changes the block to match.
    shape: Shape,
    /// The inline syntax the text is written in.
    syntax: Syntax,
    text: String,
    parsed: ParsedInline,
    /// The block's stored content when the buffer last read or wrote it.
    seen: Inline,
    selection: BufferSelection,
    /// The selection as sticky positions, to carry it across a rebuild.
    sticky: (StickyPosition, StickyPosition),
    /// The empty container this buffer's block was written into, and the
    /// block written there, which goes again when its text does.
    filled: Option<(BlockId, BlockId)>,
}

impl BlockBuffer {
    /// Open a buffer on a block with the caret at `caret`, a position in
    /// the same block.
    pub(crate) fn open(doc: &Doc, caret: &Position, syntax: &Syntax) -> Result<Self, EditorError> {
        let block = caret.block.clone();
        let seen = doc.inline(&block).ok_or_else(|| ModelError::UnknownBlock(block.clone()))?;
        let shape = Shape::of(doc, &block);
        let text = write(&seen, &shape, syntax);
        let (_, parsed) = read(&text, &shape, syntax);
        let offset = parsed.map.to_buffer(caret.offset, caret.affinity);
        let selection = BufferSelection::caret(offset);
        let sticky = stick(doc, &block, &parsed, selection)?;
        Ok(BlockBuffer {
            block,
            shape,
            syntax: syntax.clone(),
            text,
            parsed,
            seen,
            selection,
            sticky,
            filled: None,
        })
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

    /// Where the content starts: behind the prefix of a heading, on the
    /// line behind the opening fence, at the start of the text in any
    /// other block.
    pub fn content_start(&self) -> usize {
        match self.parsed.constructs.first() {
            Some(construct) if construct.kind == ConstructKind::HeadingPrefix => construct.markers[0].end,
            Some(construct) if construct.kind == ConstructKind::Fence => construct.markers[0].end + 1,
            _ => 0,
        }
    }

    /// Where the content ends: in front of the line of the closing fence,
    /// at the end of the text in any other block.
    pub fn content_end(&self) -> usize {
        match self.parsed.constructs.first() {
            Some(construct) if construct.kind == ConstructKind::Fence => {
                (construct.markers[1].start.saturating_sub(1)).max(self.content_start())
            }
            _ => self.text.len(),
        }
    }

    /// Whether the text stands between fences.
    pub fn is_fenced(&self) -> bool {
        matches!(self.shape, Shape::Fenced(_))
    }

    /// Whether the text is the line of a divider.
    pub fn is_divider(&self) -> bool {
        self.shape == Shape::Divider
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
        self.splice(doc, range, insert, true)
    }

    /// Replace as [`replace`](Self::replace) does, but leave a paragraph
    /// that now starts with a heading's prefix a paragraph until
    /// [`settle`](Self::settle) runs, so typing and the new heading are
    /// steps of their own.
    pub(crate) fn type_over(
        &mut self,
        doc: &mut Doc,
        range: Range<usize>,
        insert: &str,
    ) -> Result<(), EditorError> {
        self.splice(doc, range, insert, false)
    }

    /// Whether the buffer is on a block that takes no text and holds no
    /// blocks yet, such as an empty quote.
    pub(crate) fn is_empty_container(&self) -> bool {
        self.shape == Shape::Empty
    }

    /// Give an empty container the block it takes first, such as a
    /// paragraph in a quote or a row with a cell in a table, and move the
    /// buffer into it. Elsewhere this does nothing.
    pub(crate) fn fill(&mut self, doc: &mut Doc) -> Result<(), EditorError> {
        if self.shape != Shape::Empty {
            return Ok(());
        }
        let schema = doc.schema().clone();
        let mut kind = doc.kind(&self.block).unwrap_or_default();
        let container = self.block.clone();
        let blocks = doc.edit(Origin::Local, |edit| {
            let mut blocks = Vec::new();
            while schema.spec(&kind).text == TextKind::None {
                kind = match &schema.spec(&kind).children {
                    Children::Flow => kind::PARAGRAPH.to_owned(),
                    Children::Only(kinds) if !kinds.is_empty() => kinds[0].clone(),
                    _ => return Ok(blocks),
                };
                let parent = blocks.last().unwrap_or(&container);
                blocks.push(edit.insert_block(Parent::Block(parent), 0, NewBlock::new(kind.clone()))?);
            }
            Ok::<_, ModelError>(blocks)
        })?;
        let (Some(first), Some(last)) = (blocks.first(), blocks.last()) else { return Ok(()) };
        *self = BlockBuffer::open(doc, &Position::new(last.clone(), 0, Affinity::After), &self.syntax)?;
        self.filled = Some((container, first.clone()));
        Ok(())
    }

    /// Whether the block is a paragraph whose text reads as a heading.
    pub(crate) fn reads_as_heading(&self) -> bool {
        self.shape == Shape::Paragraph && self.syntax.parse_heading(&self.text).is_some()
    }

    /// Give the block the shape its text reads as.
    pub(crate) fn settle(&mut self, doc: &mut Doc) -> Result<(), EditorError> {
        let selection = self.selection;
        self.splice(doc, 0..0, "", true)?;
        self.set_selection(doc, selection)
    }

    fn splice(
        &mut self,
        doc: &mut Doc,
        range: Range<usize>,
        insert: &str,
        headings: bool,
    ) -> Result<(), EditorError> {
        self.check_range(&range)?;
        debug_assert_eq!(doc.inline(&self.block).as_ref(), Some(&self.seen), "the buffer is in step");
        if !insert.is_empty() {
            self.fill(doc)?;
        }
        let mut text = String::with_capacity(self.text.len() - range.len() + insert.len());
        text.push_str(&self.text[..range.start]);
        text.push_str(insert);
        text.push_str(&self.text[range.end..]);
        let (mut shape, mut parsed) = read(&text, &self.shape, &self.syntax);
        if !headings && self.shape == Shape::Paragraph && matches!(shape, Shape::Heading(_)) {
            (shape, parsed) = (Shape::Paragraph, self.syntax.parse_inline(&text));
        }
        doc.edit(Origin::Local, |edit| {
            // Marks go into a block only once it takes them, and text
            // only into one that has any.
            let takes_less = matches!(shape, Shape::Fenced(_) | Shape::Divider);
            if takes_less {
                edit.set_inline(&self.block, &parsed.content)?;
            }
            if shape != self.shape {
                set_shape(edit, &self.block, &self.shape, &shape)?;
            }
            if !takes_less {
                edit.set_inline(&self.block, &parsed.content)?;
            }
            Ok::<_, ModelError>(())
        })?;

        self.shape = shape;
        self.seen = parsed.content.clone();
        self.text = text;
        self.parsed = parsed;
        self.selection = BufferSelection::caret(range.start + insert.len());
        self.sticky = stick(doc, &self.block, &self.parsed, self.selection)?;
        if let Some((container, written)) = self.filled.clone().filter(|_| self.text.is_empty()) {
            doc.edit(Origin::Local, |edit| edit.remove_block(&written))?;
            *self = BlockBuffer::open(doc, &Position::new(container, 0, Affinity::After), &self.syntax)?;
        }
        Ok(())
    }

    /// Delete the selection, or the character before the caret.
    pub(crate) fn backspace(&mut self, doc: &mut Doc) -> Result<(), EditorError> {
        let mut range = self.selection.range();
        if range.is_empty() {
            let Some(previous) = previous_boundary(&self.text, range.start) else { return Ok(()) };
            range.start = previous;
        }
        self.delete_range(doc, range)
    }

    /// Delete the selection, or the character behind the caret.
    pub(crate) fn delete(&mut self, doc: &mut Doc) -> Result<(), EditorError> {
        let mut range = self.selection.range();
        if range.is_empty() {
            let Some(next) = next_boundary(&self.text, range.end) else { return Ok(()) };
            range.end = next;
        }
        self.delete_range(doc, range)
    }

    /// Delete a range of the text. An escaped character goes with its
    /// backslash, which would otherwise turn into a character of its own,
    /// and a character reference such as `&amp;` goes whole.
    pub(crate) fn delete_range(&mut self, doc: &mut Doc, mut range: Range<usize>) -> Result<(), EditorError> {
        for construct in &self.parsed.constructs {
            let whole = match construct.kind {
                ConstructKind::Escape => {
                    range.start <= construct.markers[0].end && construct.range.end <= range.end
                }
                ConstructKind::Entity => {
                    range.start < construct.range.end && construct.range.start < range.end
                }
                _ => false,
            };
            if whole {
                range = range.start.min(construct.range.start)..range.end.max(construct.range.end);
            }
        }
        self.replace(doc, range, "")
    }

    /// Catch up with the document after something other than this buffer
    /// changed it.
    pub(crate) fn refresh(&mut self, doc: &Doc) -> Refresh {
        let Some(now) = doc.inline(&self.block) else { return Refresh::Gone };
        // Another replica may also have changed what kind of block this
        // is, and with it whether its text is Markdown.
        let shape = Shape::of(doc, &self.block);
        if now == self.seen && shape == self.shape {
            return Refresh::Unchanged;
        }
        self.shape = shape;
        // The sticky positions already moved with the remote edits.
        let anchor = doc.resolve(&self.sticky.0);
        let head = doc.resolve(&self.sticky.1);

        self.text = write(&now, &self.shape, &self.syntax);
        self.parsed = read(&self.text, &self.shape, &self.syntax).1;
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

fn heading_level(doc: &Doc, block: &BlockId) -> u8 {
    let level = match doc.attr(block, attr::LEVEL) {
        Some(AttrValue::Int(level)) => level,
        _ => 1,
    };
    level.clamp(1, 6) as u8
}

pub(crate) fn write(content: &Inline, shape: &Shape, syntax: &Syntax) -> String {
    match shape {
        Shape::Paragraph => {
            // Text such as `***` or `# a` would read as a divider's line
            // or a heading.
            let text = syntax.serialize_inline(content);
            if parse_divider(&text).is_none() && syntax.parse_heading(&text).is_none() {
                return text;
            }
            let indent = text.len() - text.trim_start_matches(' ').len();
            format!("{}\\{}", &text[..indent], &text[indent..])
        }
        Shape::Text => syntax.serialize_inline(content),
        Shape::Heading(level) => syntax.serialize_heading(*level, content),
        Shape::Fenced(fence) => serialize_fenced(fence, &content.plain_text()),
        Shape::Divider => "---".to_owned(),
        Shape::Plain => content.plain_text(),
        Shape::Empty => String::new(),
    }
}

/// Parse the text of a block of the given shape. The text also says the
/// shape the block has now: a heading without its prefix, code without
/// whole fences and a divider that lost its line are paragraphs, a
/// paragraph between fences is code or math, and a paragraph that is a
/// divider's line or starts with a heading's prefix is that block.
pub(crate) fn read(text: &str, shape: &Shape, syntax: &Syntax) -> (Shape, ParsedInline) {
    match shape {
        Shape::Plain => (Shape::Plain, parse_plain(text)),
        Shape::Empty => (Shape::Empty, parse_plain(text)),
        Shape::Text => (Shape::Text, syntax.parse_inline(text)),
        Shape::Heading(_) => match syntax.parse_heading(text) {
            Some((level, parsed)) => (Shape::Heading(level), parsed),
            None => (Shape::Paragraph, syntax.parse_inline(text)),
        },
        Shape::Paragraph | Shape::Fenced(_) | Shape::Divider => {
            if let Some((fence, parsed)) = parse_fenced(text) {
                (Shape::Fenced(fence), parsed)
            } else if let Some(parsed) = parse_divider(text) {
                (Shape::Divider, parsed)
            } else if let Some((level, parsed)) = syntax.parse_heading(text) {
                (Shape::Heading(level), parsed)
            } else {
                (Shape::Paragraph, syntax.parse_inline(text))
            }
        }
    }
}

fn set_shape(edit: &mut Edit<'_>, block: &BlockId, old: &Shape, new: &Shape) -> Result<(), ModelError> {
    if let Some(kind) = new.kind().filter(|kind| old.kind() != Some(kind)) {
        edit.set_kind(block, kind)?;
    }
    let level = match new {
        Shape::Heading(level) => Some(AttrValue::Int((*level).into())),
        _ => None,
    };
    let info = match new {
        Shape::Fenced(Fence::Code(info)) if !info.is_empty() => Some(AttrValue::Str(info.clone())),
        _ => None,
    };
    edit.set_attr(block, attr::LEVEL, level)?;
    edit.set_attr(block, attr::INFO, info)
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
    if selection.anchor == selection.head {
        let pos = stick(selection.head, selection.head)?;
        return Ok((pos.clone(), pos));
    }
    Ok((stick(selection.anchor, selection.head)?, stick(selection.head, selection.anchor)?))
}
