//! The whole document as one text, for a view that edits it as text, as
//! the web view does with CodeMirror.
//!
//! Every block is one line of the text, or several for code, and the lines
//! are joined by line breaks. The block with the caret shows its buffer,
//! every other block the Markdown its buffer would start with, except that
//! code and math leave out their fences. Bullets, numbers, task boxes and
//! quote bars are not in the text. The view draws them from each line's
//! [`LineInfo`].
//!
//! The view tells the projection what the user did to its text. The
//! projection hands it to the editor and answers with what the view has to
//! change so that its text equals the projection again. For plain typing
//! that is nothing.
//!
//! The lines are also what the view holds: a change of the view is applied
//! to them first, and the answer is what differs from them afterwards. So a
//! key costs the lines it touches, not the length of the document. Places
//! are counted in the view's [`Unit`].

use std::ops::Range;

use folio_markdown::{ParsedInline, attr};
use folio_model::{AttrValue, BlockId, IdMap, Inline, Node, Position, Schema, TextKind, kind};

use crate::buffer::{BufferSelection, EditorError, Shape, read, write};
use crate::callout::{self, Callout};
use crate::editor::{Editor, Selection};
use crate::input::InputState;

type Result<T> = std::result::Result<T, EditorError>;

/// How a view counts places in its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// UTF-8 bytes, as Folio does.
    Byte,
    /// UTF-16 code units, as JavaScript does.
    Utf16,
}

impl Unit {
    pub fn len(self, text: &str) -> usize {
        match self {
            Unit::Byte => text.len(),
            Unit::Utf16 => text.encode_utf16().count(),
        }
    }

    /// The byte offset of a place in `text`. A place inside a character
    /// goes to the start of the character.
    pub fn to_byte(self, text: &str, at: usize) -> usize {
        match self {
            Unit::Byte => {
                let mut at = at.min(text.len());
                while !text.is_char_boundary(at) {
                    at -= 1;
                }
                at
            }
            Unit::Utf16 => {
                let mut units = 0;
                for (byte, c) in text.char_indices() {
                    if units + c.len_utf16() > at {
                        return byte;
                    }
                    units += c.len_utf16();
                }
                text.len()
            }
        }
    }
}

/// What a view draws around the text of a block.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineInfo {
    pub kind: String,
    /// How many list items hold the block.
    pub depth: u32,
    /// The quotes that hold the block, outermost first.
    pub quoted: Vec<Quote>,
    /// The level of a heading.
    pub level: Option<u8>,
    /// The number of an item in an ordered list. `None` for a bullet.
    pub number: Option<i64>,
    /// Whether a task is done. `None` for anything but a task.
    pub checked: Option<bool>,
    /// The info string of a code block, which starts with its language.
    pub info: Option<String>,
    /// Where a table cell is in its table.
    pub cell: Option<Cell>,
}

/// A quote that holds a block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quote {
    pub id: BlockId,
    /// How many list items hold the quote.
    pub depth: u32,
    /// The quote's first block, where that is a paragraph. A callout's
    /// marker is there.
    pub head: Option<BlockId>,
}

/// Where a table cell is: row 0 is the head. `align` is the alignment of
/// its column, `l`, `c`, `r` or `-`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub table: BlockId,
    pub row: u32,
    pub column: u32,
    pub align: char,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub block: BlockId,
    pub text: String,
    /// The length of the text in the view's unit.
    pub len: usize,
    pub info: LineInfo,
    /// What a line without the caret was written from, so it is written
    /// again only when that changes. `None` for the line with the caret
    /// and for a line the view changed.
    source: Option<Inline>,
}

/// Replace `from..to` of the view's text with `insert`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub from: usize,
    pub to: usize,
    pub insert: String,
}

/// What a view does after a call: apply the changes, in order, then put
/// the selection at `anchor..head`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub changes: Vec<Change>,
    pub anchor: usize,
    pub head: usize,
}

pub struct Projection {
    unit: Unit,
    lines: Vec<Line>,
    index: IdMap<usize>,
    prefix: PrefixSums,
    /// The block whose line shows its buffer.
    active: Option<BlockId>,
    /// The line the view typed into ahead of the core. The core may leave
    /// its block as it was, as Enter in a table cell does, so the next
    /// answer writes the line again.
    typed: Option<BlockId>,
    /// The shape counter of the document when the lines were laid out.
    shape: u64,
    /// The lines no longer stand one for each block, after the view
    /// changed text across lines or a change failed, so the next answer
    /// lays them out again.
    stale: bool,
}

impl Projection {
    pub fn new(editor: &Editor, unit: Unit) -> Self {
        let mut projection = Projection {
            unit,
            lines: Vec::new(),
            index: IdMap::default(),
            prefix: PrefixSums::default(),
            active: editor.buffer().map(|buffer| buffer.block().clone()),
            typed: None,
            shape: editor.doc().take_changes().shape,
            stale: false,
        };
        projection.lay_out(editor, false);
        projection
    }

    pub fn unit(&self) -> Unit {
        self.unit
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// The text the view shows. It costs the whole document.
    pub fn text(&self) -> String {
        let mut text = String::with_capacity(self.lines.iter().map(|line| line.text.len() + 1).sum());
        for (index, line) in self.lines.iter().enumerate() {
            if index > 0 {
                text.push('\n');
            }
            text.push_str(&line.text);
        }
        text
    }

    /// Where each line starts in the text, and one more entry one past the
    /// end of the text.
    pub fn starts(&self) -> Vec<usize> {
        starts_of(&self.lines)
    }

    /// Where line `index` starts in the text, or one past the end of the text
    /// when `index == self.lines().len()`, in O(log N).
    pub fn line_start(&self, index: usize) -> usize {
        self.prefix.prefix_sum(index)
    }

    /// The total length of the view's text, in the view's [`Unit`], in O(1).
    pub fn text_len(&self) -> usize {
        self.prefix.text_len()
    }

    /// The line of a block, if it has one.
    pub fn line_of(&self, block: &BlockId) -> Option<usize> {
        self.index.get(block).copied()
    }

    /// The line a place in the text is on, and the byte offset within it.
    pub fn locate(&self, at: usize) -> (usize, usize) {
        let (index, local) = self.prefix.locate(at);
        (index, self.unit.to_byte(&self.lines[index].text, local))
    }

    /// A place in a line, in the view's unit, for a byte offset in it.
    pub fn place(&self, index: usize, byte: usize) -> usize {
        let text = &self.lines[index].text;
        match self.unit {
            Unit::Byte => byte,
            Unit::Utf16 => text[..byte.min(text.len())].encode_utf16().count(),
        }
    }

    /// The parse of a line, for a view that styles it.
    pub fn parsed(&self, editor: &Editor, index: usize) -> ParsedInline {
        let line = &self.lines[index];
        if let Some(buffer) = editor.buffer().filter(|buffer| buffer.block() == &line.block) {
            return buffer.parsed().clone();
        }
        read(&line.text, &inactive_shape(editor.doc().schema(), &line.info), editor.syntax()).1
    }

    /// The callout that holds a line, and the line that starts it: the
    /// nearest quote around the line whose first paragraph starts with a
    /// callout's marker.
    pub fn callout(&self, editor: &Editor, index: usize) -> Option<(usize, Callout)> {
        self.lines[index].info.quoted.iter().rev().find_map(|quote| self.callout_of(editor, quote))
    }

    /// The callout a quote is, and the line that starts it.
    pub fn callout_of(&self, editor: &Editor, quote: &Quote) -> Option<(usize, Callout)> {
        if !editor.callouts() {
            return None;
        }
        let at = self.line_of(quote.head.as_ref()?)?;
        let text = &self.lines[at].text;
        // Most quotes are not callouts, and this spares them a parse.
        if !text.starts_with("[!") {
            return None;
        }
        Some((at, callout::header(text, &self.parsed(editor, at))?))
    }

    /// How many quote markers, `>`, a line shows in front of its text: one
    /// for each quote around it while its block has the caret, as a
    /// heading shows its `#`. They are not in the text, so they cannot be
    /// edited. A table cell shows none, since its row holds the `>`.
    pub fn quote_markers(&self, index: usize) -> usize {
        let line = &self.lines[index];
        match self.active.as_ref() == Some(&line.block) && line.info.cell.is_none() {
            true => line.info.quoted.len(),
            false => 0,
        }
    }

    /// The view replaced `from..to` of its text with `insert` and put its
    /// selection at `anchor..head`, in its text after the change.
    pub fn input(
        &mut self,
        editor: &mut Editor,
        from: usize,
        to: usize,
        insert: &str,
        anchor: usize,
        head: usize,
    ) -> Result<Update> {
        // A document without blocks shows one empty line.
        if self.lines.is_empty() && to == 0 {
            editor.open_empty()?;
            self.catch_up(editor);
        }
        let result = self.take_input(editor, from, to, insert, anchor, head);
        if result.is_err() {
            self.stale = true;
        }
        let correction = result?;
        let mut update = self.catch_up(editor);
        update.changes.splice(0..0, correction);
        Ok(update)
    }

    fn take_input(
        &mut self,
        editor: &mut Editor,
        from: usize,
        to: usize,
        insert: &str,
        anchor: usize,
        head: usize,
    ) -> Result<Option<Change>> {
        let end = self.text_len();
        if self.lines.is_empty() || from > to || to > end {
            return Err(EditorError::InvalidRange(from..to));
        }
        let (first, from_local) = self.prefix.locate(from);
        let (last, to_local) = self.prefix.locate(to);
        let start = self.unit.to_byte(&self.lines[first].text, from_local);
        let floor = self.unit.to_byte(&self.lines[last].text, to_local);
        let place = |index: usize, byte: usize| self.unit.len(&self.lines[index].text[..byte]);
        let ceil = match place(last, floor) < to_local {
            true => floor + self.lines[last].text[floor..].chars().next().map_or(0, char::len_utf8),
            false => floor,
        };
        // A change that cuts into a character takes all of it, and text put
        // into one goes in front of it. The answer then tells the view what
        // it holds in place of the halves.
        let end = if from < to { ceil } else { floor };
        let correction = (place(first, start) < from_local || to_local < place(last, ceil)).then(|| Change {
            from: from - (from_local - place(first, start)),
            to: from + self.unit.len(insert) + (place(last, ceil) - to_local),
            insert: format!("{insert}{}", &self.lines[last].text[end..ceil]),
        });
        if first == last {
            let block = self.lines[first].block.clone();
            if editor.buffer().map(|buffer| buffer.block()) != Some(&block) {
                let caret = self.position(editor, first, start);
                editor.select(&Selection::caret(caret))?;
            }
            self.typed = Some(block.clone());
            // Code or a divider that just opened has fences or a line in
            // its buffer that its line did not show yet.
            let (before, after) = match editor.buffer() {
                Some(buffer) if buffer.is_fenced() && buffer.text() != self.lines[first].text => {
                    let text = buffer.text();
                    (text[..buffer.content_start()].to_owned(), text[buffer.content_end()..].to_owned())
                }
                Some(buffer) if buffer.is_divider() && buffer.text() != self.lines[first].text => {
                    (buffer.text().to_owned(), String::new())
                }
                _ => (String::new(), String::new()),
            };
            let unit = self.unit;
            let line_start = self.line_start(first);
            let old_len = self.lines[first].len;
            let line = &mut self.lines[first];
            line.text.replace_range(start..end, insert);
            line.len = unit.len(&line.text);
            line.source = None;
            let new_len = line.len;
            self.prefix.update(first, old_len, new_len);
            let line = &self.lines[first];
            // The selection, where the view put it in this line.
            let inside = |at: usize| match at.checked_sub(line_start) {
                Some(local) if local <= line.len => unit.to_byte(&line.text, local),
                _ => start + insert.len(),
            };
            let selection =
                BufferSelection { anchor: before.len() + inside(anchor), head: before.len() + inside(head) };
            let text = format!("{before}{}{after}", line.text);
            editor.apply_input(&InputState { text, selection, composing: None })?;
        } else {
            let selection = Selection {
                anchor: self.position(editor, first, start),
                head: self.position(editor, last, end),
            };
            editor.select(&selection)?;
            let mut text = self.lines[first].text[..start].to_owned();
            text.push_str(insert);
            text.push_str(&self.lines[last].text[end..]);
            self.lines[first].len = self.unit.len(&text);
            self.lines[first].text = text;
            self.lines[first].source = None;
            self.lines.drain(first + 1..=last);
            self.prefix.rebuild(&self.lines);
            self.stale = true;
            if insert.is_empty() {
                editor.delete_selection()?;
            } else if insert.contains('\n') {
                editor.paste(insert)?;
            } else {
                editor.insert(insert)?;
            }
        }
        Ok(correction)
    }

    /// The view moved its selection to `anchor..head`.
    pub fn select(&mut self, editor: &mut Editor, anchor: usize, head: usize) -> Result<Update> {
        if self.lines.is_empty() && anchor == 0 && head == 0 {
            return Ok(self.catch_up(editor));
        }
        let end = self.text_len();
        if self.lines.is_empty() || anchor > end || head > end {
            return Err(EditorError::InvalidRange(anchor..head));
        }
        let (anchor_line, anchor_local) = self.prefix.locate(anchor);
        let (head_line, head_local) = self.prefix.locate(head);
        let to_byte = |index: usize, local: usize| self.unit.to_byte(&self.lines[index].text, local);
        let open = editor.buffer().map(|buffer| buffer.block());
        // The source of an atom has no document positions inside it, so a
        // selection in the open line stays in buffer offsets.
        if anchor_line == head_line && open == Some(&self.lines[head_line].block) {
            let anchor = to_byte(anchor_line, anchor_local);
            let head = to_byte(head_line, head_local);
            editor.set_selection(BufferSelection { anchor, head })?;
            return Ok(self.catch_up(editor));
        }
        let selection = Selection {
            anchor: self.position(editor, anchor_line, to_byte(anchor_line, anchor_local)),
            head: self.position(editor, head_line, to_byte(head_line, head_local)),
        };
        editor.select(&selection)?;
        Ok(self.catch_up(editor))
    }

    /// Something other than the view changed the editor: a command, undo
    /// or an update from another replica.
    pub fn refresh(&mut self, editor: &Editor) -> Update {
        self.catch_up(editor)
    }

    /// Bring the lines up to date and say how the view gets there from
    /// what it holds.
    fn catch_up(&mut self, editor: &Editor) -> Update {
        let doc_changes = editor.doc().take_changes();
        let active = editor.buffer().map(|buffer| buffer.block().clone());
        let was_active = std::mem::replace(&mut self.active, active.clone());
        let typed = self.typed.take();
        let mut changes = Vec::new();
        if doc_changes.shape != self.shape || self.stale {
            self.shape = doc_changes.shape;
            let index_valid = !self.stale;
            self.stale = false;
            changes.extend(self.lay_out(editor, index_valid));
        } else {
            let mut touched: Vec<usize> = doc_changes
                .texts
                .iter()
                .chain(&was_active)
                .chain(&active)
                .chain(&typed)
                .filter_map(|block| self.index.get(block).copied())
                .collect();
            touched.sort_unstable();
            touched.dedup();
            // Later lines move by what earlier rewrites added or removed,
            // which `self.prefix` tracks incrementally as each line updates.
            for index in touched {
                if let Some(buffer) =
                    editor.buffer().filter(|buffer| buffer.block() == &self.lines[index].block)
                    && self.lines[index].text == buffer.text()
                {
                    self.lines[index].source = None;
                    continue;
                }
                let old = std::mem::take(&mut self.lines[index].text);
                self.rewrite(editor, index);
                let new = &self.lines[index].text;
                if let Some((prefix, old_end, inserted)) = differ(&old, new) {
                    let start = self.line_start(index);
                    let from = start + self.unit.len(&old[..prefix]);
                    let to = start + self.unit.len(&old[..old_end]);
                    let insert = new[inserted].to_owned();
                    changes.push(Change { from, to, insert });
                }
            }
        }
        // Debug builds and tests check the lines against the tree.
        #[cfg(debug_assertions)]
        {
            let tree = editor.doc().tree();
            let mut found = Vec::new();
            let mut quotes = Vec::new();
            walk(&tree.blocks, 0, 0..0, editor.doc().schema(), &mut quotes, &mut found);
            assert_eq!(found.len(), self.lines.len(), "a line for every block");
            assert_eq!(self.index.len(), self.lines.len(), "an index entry for every line");
            let mut expected_start = 0;
            for (index, (item, line)) in found.into_iter().zip(&self.lines).enumerate() {
                assert_eq!(self.index.get(&line.block), Some(&index), "index matches line position");
                assert_eq!(self.line_start(index), expected_start, "prefix sum matches line start");
                let info = item.to_line_info(&quotes);
                let shown = self.text_of(editor, &item.node.id, &info, item.node.text.clone()).0;
                assert_eq!(shown, line.text, "the line of {:?} is what the block shows", info.kind);
                assert_eq!(line.len, self.unit.len(&line.text));
                expected_start += line.len + 1;
            }
            assert_eq!(self.line_start(self.lines.len()), expected_start);
        }
        let (anchor, head) = self.selection(editor);
        Update { changes, anchor, head }
    }

    /// Lay the lines out again from the tree. A line whose block did not
    /// change keeps its text. Returns how the view's text changes.
    fn lay_out(&mut self, editor: &Editor, index_valid: bool) -> Option<Change> {
        let tree = editor.doc().tree();
        let mut found = Vec::with_capacity(self.lines.len() + 1);
        let mut quotes = Vec::new();
        walk(&tree.blocks, 0, 0..0, editor.doc().schema(), &mut quotes, &mut found);
        let active = editor.buffer().map(|buffer| buffer.block());
        let same_line = |line: &Line, item: &FoundLine<'_>| {
            line.block == item.node.id
                && active != Some(&item.node.id)
                && line.source.as_ref() == Some(&item.node.text)
                && item.matches_info(&line.info, &quotes)
        };
        let old_len = self.lines.len();
        let new_len = found.len();
        let prefix = self.lines.iter().zip(&found).take_while(|(line, item)| same_line(line, item)).count();
        let room = old_len.min(new_len) - prefix;
        let suffix = self
            .lines
            .iter()
            .rev()
            .zip(found.iter().rev())
            .take(room)
            .take_while(|(line, item)| same_line(line, item))
            .count();
        let old_mid_end = old_len - suffix;
        let new_mid_end = new_len - suffix;
        if prefix == old_mid_end && prefix == new_mid_end {
            if !index_valid {
                self.index = index_of(&self.lines);
            }
            return None;
        }
        let prefix_start = self.line_start(prefix);
        let (diff_start, region) = middle_region(prefix, suffix, prefix_start);
        let old_region = region(&self.lines[prefix..old_mid_end]);
        let old_mid_len = old_mid_end - prefix;
        let new_mid_len = new_mid_end - prefix;
        let same_count = new_len == old_len && index_valid;
        let old_lens: Vec<usize> = if same_count {
            self.lines[prefix..old_mid_end].iter().map(|line| line.len).collect()
        } else {
            Vec::new()
        };

        if index_valid && old_len > 0 {
            for line in &self.lines[prefix..old_mid_end] {
                self.index.remove(&line.block);
            }
        }

        // Reuse any unchanged lines that moved within the middle stretch.
        let old_mid_map = if old_mid_len > 8 {
            let mut map = IdMap::with_capacity_and_hasher(old_mid_len, Default::default());
            for (offset, line) in self.lines[prefix..old_mid_end].iter().enumerate() {
                map.insert(line.block.clone(), offset);
            }
            Some(map)
        } else {
            None
        };
        let mut taken = vec![false; old_mid_len];
        let mut new_middle = Vec::with_capacity(new_mid_len);
        for item in &found[prefix..new_mid_end] {
            let reused = if old_mid_len == 0 {
                None
            } else {
                let candidate = match &old_mid_map {
                    Some(map) => map.get(&item.node.id).copied(),
                    None => {
                        self.lines[prefix..old_mid_end].iter().position(|line| line.block == item.node.id)
                    }
                };
                candidate.and_then(|offset| {
                    if taken[offset] {
                        return None;
                    }
                    let line = &mut self.lines[prefix + offset];
                    if !same_line(line, item) {
                        return None;
                    }
                    taken[offset] = true;
                    Some(Line {
                        block: line.block.clone(),
                        text: std::mem::take(&mut line.text),
                        len: line.len,
                        info: std::mem::take(&mut line.info),
                        source: line.source.take(),
                    })
                })
            };
            let line = match reused {
                Some(line) => line,
                None => {
                    // The tree's text shares its storage with the next
                    // tree's, so the next comparison is a pointer check.
                    let info = item.to_line_info(&quotes);
                    let (text, source) = self.text_of(editor, &item.node.id, &info, item.node.text.clone());
                    let len = self.unit.len(&text);
                    Line { block: item.node.id.clone(), text, len, info, source }
                }
            };
            new_middle.push(line);
        }

        self.lines.splice(prefix..old_mid_end, new_middle);
        if !index_valid || old_len == 0 {
            self.index = index_of(&self.lines);
        } else {
            for (offset, line) in self.lines[prefix..new_mid_end].iter().enumerate() {
                self.index.insert(line.block.clone(), prefix + offset);
            }
            if new_len != old_len {
                for (offset, line) in self.lines[new_mid_end..].iter().enumerate() {
                    if let Some(slot) = self.index.get_mut(&line.block) {
                        *slot = new_mid_end + offset;
                    }
                }
            }
        }
        if same_count {
            for (offset, old_len) in old_lens.into_iter().enumerate() {
                let at = prefix + offset;
                self.prefix.update(at, old_len, self.lines[at].len);
            }
        } else {
            self.prefix.rebuild(&self.lines);
        }

        let new_region = region(&self.lines[prefix..new_mid_end]);
        let (common, old_end, inserted) = differ(&old_region, &new_region)?;
        Some(Change {
            from: diff_start + self.unit.len(&old_region[..common]),
            to: diff_start + self.unit.len(&old_region[..old_end]),
            insert: new_region[inserted].to_owned(),
        })
    }

    /// Write one line again from the editor.
    fn rewrite(&mut self, editor: &Editor, index: usize) {
        let line = &self.lines[index];
        let (text, source) =
            if let Some(buffer) = editor.buffer().filter(|buffer| buffer.block() == &line.block) {
                (buffer.text().to_owned(), None)
            } else {
                let content = editor.doc().inline(&line.block).unwrap_or_default();
                self.text_of(editor, &line.block, &line.info, content)
            };
        let len = self.unit.len(&text);
        let line = &mut self.lines[index];
        let old_len = line.len;
        (line.text, line.source, line.len) = (text, source, len);
        self.prefix.update(index, old_len, len);
    }

    /// The text of a block's line: its buffer while it has the caret, else
    /// what its buffer would start with, and what that was written from.
    fn text_of(
        &self,
        editor: &Editor,
        block: &BlockId,
        info: &LineInfo,
        content: Inline,
    ) -> (String, Option<Inline>) {
        if let Some(buffer) = editor.buffer().filter(|buffer| buffer.block() == block) {
            return (buffer.text().to_owned(), None);
        }
        let text = match text_kind(editor.doc().schema(), &info.kind) {
            TextKind::None => String::new(),
            TextKind::Plain => content.plain_text(),
            TextKind::Rich => write(&content, &inactive_shape(editor.doc().schema(), info), editor.syntax()),
        };
        (text, Some(content))
    }

    /// The document position of a place in the view's text.
    pub fn position_at(&self, editor: &Editor, at: usize) -> Position {
        let (index, local) = self.locate(at);
        self.position(editor, index, local)
    }

    /// The document position of a byte offset in a line.
    fn position(&self, editor: &Editor, index: usize, local: usize) -> Position {
        let line = &self.lines[index];
        if let Some(buffer) = editor.buffer().filter(|buffer| buffer.block() == &line.block) {
            return buffer.position(local);
        }
        let (content, affinity) = self.parsed(editor, index).map.to_content(local);
        Position::new(line.block.clone(), content, affinity)
    }

    /// The editor's selection as places in the text.
    pub fn selection(&self, editor: &Editor) -> (usize, usize) {
        let (Some(selection), Some(buffer)) = (editor.selection(), editor.buffer()) else { return (0, 0) };
        let Some(&head_line) = self.index.get(buffer.block()) else { return (0, 0) };
        let head_start = self.line_start(head_line);
        let own = buffer.selection();
        let head = head_start + self.place(head_line, own.head);
        let anchor = if selection.anchor.block == selection.head.block {
            head_start + self.place(head_line, own.anchor)
        } else {
            self.index.get(&selection.anchor.block).map_or(head, |&index| {
                let anchor = &selection.anchor;
                let local = self.parsed(editor, index).map.to_buffer(anchor.offset, anchor.affinity);
                self.line_start(index) + self.place(index, local)
            })
        };
        (anchor, head)
    }
}

/// How the line of a block without the caret is written. Code and math
/// show their text without fences.
fn inactive_shape(schema: &Schema, info: &LineInfo) -> Shape {
    match (text_kind(schema, &info.kind), info.level) {
        (TextKind::Rich, Some(level)) => Shape::Heading(level),
        (TextKind::Rich, None) => Shape::Text,
        _ => Shape::Plain,
    }
}

fn text_kind(schema: &Schema, kind: &str) -> TextKind {
    schema.spec(kind).text
}

/// Incremental prefix sums of `line.len + 1`, maintained in a Fenwick tree
/// (Binary Indexed Tree) so line start offsets, offset lookups, and single-line
/// length updates take O(log N) without allocating.
#[derive(Clone, Debug, Default)]
struct PrefixSums {
    /// 1-indexed Fenwick tree of `line.len + 1` values; `tree.len() == lines.len() + 1`.
    tree: Vec<usize>,
    /// Sum of all `line.len + 1` entries (= `starts[lines.len()]`).
    total: usize,
}

impl PrefixSums {
    fn len(&self) -> usize {
        self.tree.len().saturating_sub(1)
    }

    fn text_len(&self) -> usize {
        self.total.saturating_sub(1)
    }

    fn rebuild(&mut self, lines: &[Line]) {
        let n = lines.len();
        self.tree.clear();
        self.tree.reserve(n + 1);
        self.tree.push(0);
        let mut total = 0;
        for line in lines {
            let span = line.len + 1;
            self.tree.push(span);
            total += span;
        }
        for i in 1..=n {
            let parent = i + (i & i.wrapping_neg());
            if parent <= n {
                self.tree[parent] += self.tree[i];
            }
        }
        self.total = total;
    }

    fn update(&mut self, index: usize, old_len: usize, new_len: usize) {
        if new_len == old_len {
            return;
        }
        let n = self.len();
        let mut i = index + 1;
        if new_len > old_len {
            let diff = new_len - old_len;
            self.total += diff;
            while i <= n {
                self.tree[i] += diff;
                i += i & i.wrapping_neg();
            }
        } else {
            let diff = old_len - new_len;
            self.total -= diff;
            while i <= n {
                self.tree[i] -= diff;
                i += i & i.wrapping_neg();
            }
        }
    }

    fn prefix_sum(&self, index: usize) -> usize {
        let n = self.len();
        assert!(index <= n, "line index {index} out of bounds for {n} lines");
        if index == n {
            return self.total;
        }
        let mut sum = 0;
        let mut i = index;
        while i > 0 {
            sum += self.tree[i];
            i &= i - 1;
        }
        sum
    }

    /// The line a place in the text is on, and the place within it.
    fn locate(&self, offset: usize) -> (usize, usize) {
        let n = self.len();
        if n == 0 {
            return (0, offset);
        }
        let limit = n - 1;
        let mut pos = 0;
        let mut sum = 0;
        let mut bit = if limit == 0 { 0 } else { 1usize << (usize::BITS - 1 - limit.leading_zeros()) };
        while bit > 0 {
            let next = pos + bit;
            if next <= limit && sum + self.tree[next] <= offset {
                pos = next;
                sum += self.tree[next];
            }
            bit >>= 1;
        }
        (pos, offset - sum)
    }
}

fn index_of(lines: &[Line]) -> IdMap<usize> {
    let mut index = IdMap::with_capacity_and_hasher(lines.len(), Default::default());
    for (at, line) in lines.iter().enumerate() {
        index.insert(line.block.clone(), at);
    }
    index
}

fn starts_of(lines: &[Line]) -> Vec<usize> {
    let mut starts = Vec::with_capacity(lines.len() + 1);
    let mut at = 0;
    starts.push(0);
    for line in lines {
        at += line.len + 1;
        starts.push(at);
    }
    starts
}

/// Borrowed metadata for one line collected while walking the tree, avoiding
/// heap allocations for lines that stay unchanged.
struct FoundLine<'a> {
    node: &'a Node,
    kind: &'a str,
    depth: u32,
    quoted: Range<usize>,
    level: Option<u8>,
    number: Option<i64>,
    checked: Option<bool>,
    info: Option<&'a str>,
    cell: Option<(&'a BlockId, u32, u32, char)>,
}

impl FoundLine<'_> {
    fn matches_info(&self, info: &LineInfo, quotes: &[Quote]) -> bool {
        info.depth == self.depth
            && info.level == self.level
            && info.number == self.number
            && info.checked == self.checked
            && info.kind == self.kind
            && info.info.as_deref() == self.info
            && info.quoted.as_slice() == &quotes[self.quoted.clone()]
            && match (&info.cell, self.cell) {
                (None, None) => true,
                (Some(a), Some((table, row, column, align))) => {
                    &a.table == table && a.row == row && a.column == column && a.align == align
                }
                _ => false,
            }
    }

    fn to_line_info(&self, quotes: &[Quote]) -> LineInfo {
        LineInfo {
            kind: self.kind.to_owned(),
            depth: self.depth,
            quoted: quotes[self.quoted.clone()].to_vec(),
            level: self.level,
            number: self.number,
            checked: self.checked,
            info: self.info.map(str::to_owned),
            cell: self.cell.map(|(table, row, column, align)| Cell {
                table: table.clone(),
                row,
                column,
                align,
            }),
        }
    }
}

/// The blocks that get a line, in document order, with what holds them.
fn walk<'a>(
    nodes: &'a [Node],
    depth: u32,
    quoted: Range<usize>,
    schema: &Schema,
    quotes: &mut Vec<Quote>,
    out: &mut Vec<FoundLine<'a>>,
) {
    let mut number: Option<i64> = None;
    for node in nodes {
        let kind_str = node.kind.as_str();
        let is_item = kind_str == kind::LIST_ITEM;
        if is_item && node.attrs.get(attr::ORDERED) == Some(&AttrValue::Bool(true)) {
            number = Some(match number {
                Some(previous) => previous + 1,
                None => match node.attrs.get(attr::START) {
                    Some(AttrValue::Int(start)) => *start,
                    _ => 1,
                },
            });
        } else {
            number = None;
        }
        let level = (kind_str == kind::HEADING).then(|| match node.attrs.get(attr::LEVEL) {
            Some(AttrValue::Int(level)) => (*level).clamp(1, 6) as u8,
            _ => 1,
        });
        let checked = if is_item {
            match node.attrs.get(attr::CHECKED) {
                Some(AttrValue::Bool(checked)) => Some(*checked),
                _ => None,
            }
        } else {
            None
        };
        let info = if kind_str == kind::CODE_BLOCK {
            match node.attrs.get(attr::INFO) {
                Some(AttrValue::Str(info)) => Some(info.as_str()),
                _ => None,
            }
        } else {
            None
        };
        if kind_str == kind::TABLE {
            table(node, depth, quoted.clone(), out);
            continue;
        }
        if node.children.is_empty() || text_kind(schema, kind_str) != TextKind::None {
            out.push(FoundLine {
                node,
                kind: kind_str,
                depth,
                quoted: quoted.clone(),
                level,
                number,
                checked,
                info,
                cell: None,
            });
        }
        if !node.children.is_empty() {
            match kind_str {
                kind::LIST_ITEM => walk(&node.children, depth + 1, quoted.clone(), schema, quotes, out),
                kind::QUOTE => {
                    let head = node.children.first().filter(|first| first.kind == kind::PARAGRAPH);
                    let start = quotes.len();
                    quotes.extend_from_within(quoted.clone());
                    quotes.push(Quote { id: node.id.clone(), depth, head: head.map(|head| head.id.clone()) });
                    let inner = start..quotes.len();
                    walk(&node.children, depth, inner, schema, quotes, out);
                }
                _ => walk(&node.children, depth, quoted.clone(), schema, quotes, out),
            }
        }
    }
}

/// The cells of a table, row by row. A table without cells gets a line of
/// its own, so that it can be seen and deleted.
fn table<'a>(node: &'a Node, depth: u32, quoted: Range<usize>, out: &mut Vec<FoundLine<'a>>) {
    let align: Vec<char> = match node.attrs.get(attr::ALIGN) {
        Some(AttrValue::Str(align)) => align.chars().collect(),
        _ => Vec::new(),
    };
    let before = out.len();
    for (row, cells) in node.children.iter().enumerate() {
        for (column, cell) in cells.children.iter().enumerate() {
            out.push(FoundLine {
                node: cell,
                kind: cell.kind.as_str(),
                depth,
                quoted: quoted.clone(),
                level: None,
                number: None,
                checked: None,
                info: None,
                cell: Some((&node.id, row as u32, column as u32, align.get(column).copied().unwrap_or('-'))),
            });
        }
    }
    if out.len() == before {
        out.push(FoundLine {
            node,
            kind: node.kind.as_str(),
            depth,
            quoted,
            level: None,
            number: None,
            checked: None,
            info: None,
            cell: None,
        });
    }
}

/// How the changed middle stretch is serialized for diffing, and where it
/// starts in the view's text.
fn middle_region(prefix: usize, suffix: usize, prefix_start: usize) -> (usize, fn(&[Line]) -> String) {
    // Each line in between brings the line break that joins it to its
    // neighbors: the one after it when lines follow, else the one before.
    if suffix > 0 {
        (prefix_start, |lines| lines.iter().map(|line| format!("{}\n", line.text)).collect())
    } else if prefix > 0 {
        (prefix_start - 1, |lines| lines.iter().map(|line| format!("\n{}", line.text)).collect())
    } else {
        (0, |lines| lines.iter().map(|line| line.text.as_str()).collect::<Vec<_>>().join("\n"))
    }
}

/// The one stretch in which two texts differ: where it starts, where it
/// ends in `old` and where it is in `new`, in bytes.
fn differ(old: &str, new: &str) -> Option<(usize, usize, Range<usize>)> {
    if old == new {
        return None;
    }
    let mut prefix = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(prefix) || !new.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let room = old.len().min(new.len()) - prefix;
    let mut suffix = old.bytes().rev().zip(new.bytes().rev()).take(room).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix) {
        suffix -= 1;
    }
    Some((prefix, old.len() - suffix, prefix..new.len() - suffix))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::load;

    /// A view that holds a text and applies what the projection answers,
    /// checking after every step that it holds the projection's text.
    struct View {
        text: String,
        unit: Unit,
        selection: (usize, usize),
    }

    impl View {
        fn open(projection: &Projection) -> Self {
            View { text: projection.text(), unit: projection.unit(), selection: (0, 0) }
        }

        fn byte(&self, at: usize) -> usize {
            self.unit.to_byte(&self.text, at)
        }

        fn len(&self) -> usize {
            self.unit.len(&self.text)
        }

        fn apply(&mut self, update: Update, projection: &Projection) {
            for change in update.changes {
                let range = self.byte(change.from)..self.byte(change.to);
                self.text.replace_range(range, &change.insert);
            }
            self.selection = (update.anchor, update.head);
            assert_eq!(self.text, projection.text(), "the view holds the projection");
        }

        /// Type over the selection, the way a text field does.
        fn typed(&mut self, editor: &mut Editor, projection: &mut Projection, insert: &str) {
            let (from, to) = (self.selection.0.min(self.selection.1), self.selection.0.max(self.selection.1));
            let range = self.byte(from)..self.byte(to);
            self.text.replace_range(range, insert);
            let caret = from + self.unit.len(insert);
            let update = projection.input(editor, from, to, insert, caret, caret).unwrap();
            self.apply(update, projection);
        }

        fn select(&mut self, editor: &mut Editor, projection: &mut Projection, anchor: usize, head: usize) {
            let update = projection.select(editor, anchor, head).unwrap();
            self.apply(update, projection);
        }
    }

    fn open(scenario: &str) -> (Editor, Projection, View) {
        open_in(scenario, Unit::Byte)
    }

    fn open_in(scenario: &str, unit: Unit) -> (Editor, Projection, View) {
        let editor = load(scenario);
        let mut projection = Projection::new(&editor, unit);
        let mut view = View::open(&projection);
        let update = projection.refresh(&editor);
        view.apply(update, &projection);
        (editor, projection, view)
    }

    #[test]
    fn every_block_is_a_line_and_structure_is_info() {
        let (_, projection, view) = open("# Title|\n\n- a **b**\n  - c\n\n1. one\n2. two\n\n> - [x] done");
        assert_eq!(view.text, "# Title\na **b**\nc\none\ntwo\ndone");
        let infos: Vec<_> = projection.lines().iter().map(|line| &line.info).collect();
        assert_eq!(infos[0].level, Some(1));
        assert_eq!((infos[1].depth, infos[2].depth), (0, 1));
        assert_eq!((infos[3].number, infos[4].number), (Some(1), Some(2)));
        assert_eq!((infos[5].quoted.len(), infos[5].checked), (1, Some(true)));
    }

    #[test]
    fn a_quote_is_a_callout_from_the_key_that_completes_its_marker() {
        let (mut editor, mut projection, mut view) = open("> [!tip|\n>\n> - item\n\nafter");
        let kinds = |editor: &Editor, projection: &Projection| {
            (0..projection.lines().len())
                .map(|index| projection.callout(editor, index).map(|(head, callout)| (head, callout.kind)))
                .collect::<Vec<_>>()
        };
        assert_eq!(kinds(&editor, &projection), [None, None, None]);
        view.typed(&mut editor, &mut projection, "]");
        assert_eq!(view.text, "[!tip]\nitem\nafter");
        let tip = Some((0, "tip".to_owned()));
        assert_eq!(kinds(&editor, &projection), [tip.clone(), tip, None]);
        editor.set_callouts(false);
        assert_eq!(kinds(&editor, &projection), [None, None, None]);
    }

    fn quote_markers(projection: &Projection) -> Vec<usize> {
        (0..projection.lines().len()).map(|index| projection.quote_markers(index)).collect()
    }

    #[test]
    fn the_line_with_the_caret_shows_a_quote_marker_for_each_quote_around_it() {
        let (mut editor, mut projection, mut view) = open("> a|\n>\n> > b\n\n- c\n\n  > d");
        assert_eq!(view.text, "a\nb\nc\nd");
        assert_eq!(quote_markers(&projection), [1, 0, 0, 0]);
        view.select(&mut editor, &mut projection, 3, 3);
        assert_eq!(quote_markers(&projection), [0, 2, 0, 0]);
        view.select(&mut editor, &mut projection, 5, 5);
        assert_eq!(quote_markers(&projection), [0, 0, 0, 0]);
        view.select(&mut editor, &mut projection, 7, 7);
        assert_eq!(quote_markers(&projection), [0, 0, 0, 1]);
        // The markers are drawn, not part of the text.
        assert_eq!(view.text, "a\nb\nc\nd");
    }

    #[test]
    fn a_callout_counts_as_the_quote_it_is_and_a_cell_shows_no_marker() {
        let (mut editor, mut projection, mut view) =
            open("> > [!tip] T‸\n> >\n> > body\n\n> | x |\n> |-|\n> | y |");
        assert_eq!(view.text, "[!tip] T\nbody\nx\ny");
        assert_eq!(quote_markers(&projection), [2, 0, 0, 0]);
        view.select(&mut editor, &mut projection, 9, 9);
        assert_eq!(quote_markers(&projection), [0, 2, 0, 0]);
        // A row of a table holds the `>`, so a cell has none to show.
        view.select(&mut editor, &mut projection, 15, 15);
        assert_eq!(quote_markers(&projection), [0, 0, 0, 0]);
    }

    #[test]
    fn typing_needs_no_answer_and_rules_answer() {
        let (mut editor, mut projection, mut view) = open("a|\n\nb");
        view.typed(&mut editor, &mut projection, "x");
        assert_eq!((view.text.as_str(), view.selection), ("ax\nb", (2, 2)));

        // A bracket brings its partner, which the view did not type.
        view.typed(&mut editor, &mut projection, "(");
        assert_eq!((view.text.as_str(), view.selection), ("ax()\nb", (3, 3)));

        // `# ` at the start turns the line into a heading that keeps its prefix.
        view.select(&mut editor, &mut projection, 5, 5);
        view.typed(&mut editor, &mut projection, "#");
        view.typed(&mut editor, &mut projection, " ");
        assert_eq!(view.text, "ax()\n# b");
        assert_eq!(projection.lines()[1].info.level, Some(1));
    }

    #[test]
    fn typing_into_code_without_the_caret_keeps_it_code() {
        let (mut editor, mut projection, mut view) = open("a|\n\n```\nxy\n```");
        assert_eq!(view.text, "a\nxy");
        // A drop lands in a line the caret is not in.
        view.selection = (3, 3);
        view.typed(&mut editor, &mut projection, "z");
        assert_eq!(view.text, "a\n```\nxzy\n```");
        assert_eq!(view.selection, (8, 8));
        assert_eq!(editor.syntax().export(&editor.doc().tree().to_blocks()), "a\n\n```\nxzy\n```\n");
    }

    #[test]
    fn a_divider_shows_its_line_at_the_caret() {
        let (mut editor, mut projection, mut view) = open("|");
        for mark in ["-", "-", "-"] {
            view.typed(&mut editor, &mut projection, mark);
        }
        assert_eq!((view.text.as_str(), projection.lines()[0].info.kind.as_str()), ("---", kind::DIVIDER));
        view.typed(&mut editor, &mut projection, "\n");
        assert_eq!((view.text.as_str(), view.selection), ("\n", (1, 1)));
        view.select(&mut editor, &mut projection, 0, 0);
        assert_eq!((view.text.as_str(), view.selection), ("---\n", (3, 3)));
    }

    #[test]
    fn leaving_a_block_writes_it_in_the_canonical_spelling() {
        let (mut editor, mut projection, mut view) = open("a|\n\nb");
        view.typed(&mut editor, &mut projection, " __c__");
        assert_eq!(view.text, "a __c__\nb");
        view.select(&mut editor, &mut projection, view.text.len(), view.text.len());
        assert_eq!(view.text, "a **c**\nb");
    }

    #[test]
    fn a_line_break_splits_and_deleting_it_joins() {
        let (mut editor, mut projection, mut view) = open("ab|");
        view.select(&mut editor, &mut projection, 1, 1);
        view.typed(&mut editor, &mut projection, "\n");
        assert_eq!((view.text.as_str(), view.selection), ("a\nb", (2, 2)));
        view.select(&mut editor, &mut projection, 1, 2);
        view.typed(&mut editor, &mut projection, "");
        assert_eq!((view.text.as_str(), view.selection), ("ab", (1, 1)));
    }

    #[test]
    fn a_line_break_typed_into_a_cell_without_the_caret_goes_to_the_next_row() {
        let (mut editor, mut projection, mut view) = open("$$\nx‸\n$$\n\n| < |\n|-|\n| k |");
        assert_eq!(view.text, "$$\nx\n$$\n<\nk");
        view.selection = (9, 9);
        view.typed(&mut editor, &mut projection, "\n");
        assert_eq!((view.text.as_str(), view.selection), ("x\n<\nk", (5, 5)));
    }

    #[test]
    fn markers_come_and_go_with_the_selection_through_the_parse() {
        let (mut editor, mut projection, mut view) = open("|a **b** c");
        view.select(&mut editor, &mut projection, 5, 5);
        let parsed = projection.parsed(&editor, 0);
        assert!(parsed.constructs.iter().any(|construct| construct.range == (2..7)));
    }

    #[test]
    fn a_selection_can_end_inside_the_source_of_an_atom() {
        let (mut editor, mut projection, mut view) = open("![A picture](cat.png)|");
        view.select(&mut editor, &mut projection, 4, 9);
        assert_eq!(view.selection, (4, 9));
    }

    #[test]
    fn a_command_answers_through_refresh() {
        let (mut editor, mut projection, mut view) = open("- a|");
        editor.enter().unwrap();
        let update = projection.refresh(&editor);
        view.apply(update, &projection);
        assert_eq!((view.text.as_str(), view.selection), ("a\n", (2, 2)));
        assert_eq!(projection.lines()[1].info.kind, kind::LIST_ITEM);
        assert!(editor.undo());
        let update = projection.refresh(&editor);
        view.apply(update, &projection);
        assert_eq!(view.text, "a");
    }

    #[derive(Clone, Debug)]
    enum Step {
        Type(String),
        Select(usize, usize),
        Enter,
        Undo,
    }

    fn arb_step() -> impl proptest::strategy::Strategy<Value = Step> {
        use proptest::prelude::*;
        prop_oneof![
            4 => proptest::sample::select(vec!["a", "é", "😀", " ", "*", "**", "_", "[", "]", "(", "#", "- ", "\n", "`", ""])
                .prop_map(|text| Step::Type(text.to_owned())),
            2 => (0usize..200, 0usize..200).prop_map(|(anchor, head)| Step::Select(anchor, head)),
            1 => Just(Step::Enter),
            1 => Just(Step::Undo),
        ]
    }

    /// The nearest place on a character at or before `at`, in the view's
    /// unit.
    fn place(view: &View, at: usize) -> usize {
        let byte = view.byte(at % (view.len() + 1));
        view.unit.len(&view.text[..byte])
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig {
            cases: std::env::var_os("PROPTEST_CASES")
                .map_or(200, |_| proptest::prelude::ProptestConfig::default().cases),
            ..proptest::prelude::ProptestConfig::default()
        })]

        /// Whatever the view does, it holds the projection's text after
        /// every answer, and every line reads back as its block.
        #[test]
        fn the_view_always_holds_the_projection(
            steps in proptest::collection::vec(arb_step(), 1..40),
            utf16 in proptest::prelude::any::<bool>(),
        ) {
            let unit = if utf16 { Unit::Utf16 } else { Unit::Byte };
            let (mut editor, mut projection, mut view) = open_in("a **b**|\n\n- c\n  - d\n\n# e", unit);
            for step in steps {
                match step {
                    Step::Type(text) => view.typed(&mut editor, &mut projection, &text),
                    Step::Select(anchor, head) => {
                        let (anchor, head) = (place(&view, anchor), place(&view, head));
                        view.select(&mut editor, &mut projection, anchor, head);
                    }
                    Step::Enter => {
                        editor.enter().unwrap();
                        let update = projection.refresh(&editor);
                        view.apply(update, &projection);
                    }
                    Step::Undo => {
                        editor.undo();
                        let update = projection.refresh(&editor);
                        view.apply(update, &projection);
                    }
                }
                proptest::prop_assert!(editor.doc().tree().is_valid(editor.doc().schema()));
                for (index, line) in projection.lines().iter().enumerate() {
                    let stored = editor.doc().inline(&line.block).unwrap_or_default();
                    if text_kind(editor.doc().schema(), &line.info.kind) == TextKind::Rich {
                        proptest::prop_assert_eq!(projection.parsed(&editor, index).content, stored);
                    }
                }
            }
        }
    }

    #[test]
    fn the_diff_keeps_characters_whole() {
        assert_eq!(differ("aé", "aè"), Some((1, 3, 1..3)));
        assert_eq!(differ("abc", "abc"), None);
        assert_eq!(differ("aaa", "aa"), Some((2, 3, 2..2)));
    }

    #[test]
    fn a_change_that_cuts_an_emoji_in_half_answers_with_the_text_in_its_place() {
        for (from, to, insert, expected) in
            [(0, 1, "", "x"), (1, 2, "", "x"), (1, 3, "", ""), (1, 1, "a", "a😀x"), (1, 2, "b", "bx")]
        {
            let (mut editor, mut projection, _) = open_in("|😀x", Unit::Utf16);
            let mut view: Vec<u16> = projection.text().encode_utf16().collect();
            view.splice(from..to, insert.encode_utf16());
            let caret = from + insert.len();
            let update = projection.input(&mut editor, from, to, insert, caret, caret).unwrap();
            for change in update.changes {
                view.splice(change.from..change.to, change.insert.encode_utf16());
            }
            assert_eq!(
                String::from_utf16(&view).ok().as_deref(),
                Some(expected),
                "{from}..{to} to {insert:?}"
            );
            assert_eq!(projection.text(), expected);
        }
    }

    #[test]
    fn a_view_in_utf16_counts_an_emoji_as_two() {
        let (mut editor, mut projection, mut view) = open_in("😀 a|\n\nb", Unit::Utf16);
        view.select(&mut editor, &mut projection, 4, 4);
        view.typed(&mut editor, &mut projection, "(");
        assert_eq!((view.text.as_str(), view.selection), ("😀 a()\nb", (5, 5)));
        view.select(&mut editor, &mut projection, 8, 8);
        view.typed(&mut editor, &mut projection, "c");
        assert_eq!((view.text.as_str(), view.selection), ("😀 a()\nbc", (9, 9)));
    }

    #[test]
    fn prefix_sums_match_starts_and_locate_across_updates() {
        let mut lines: Vec<Line> = [0usize, 1, 5, 0, 12, 3, 7, 1, 0, 4, 9]
            .into_iter()
            .enumerate()
            .map(|(i, len)| Line {
                block: BlockId::new(format!("b{i}")),
                text: "a".repeat(len),
                len,
                info: LineInfo::default(),
                source: None,
            })
            .collect();
        let check = |prefix: &PrefixSums, lines: &[Line]| {
            let starts = starts_of(lines);
            assert_eq!(prefix.len(), lines.len());
            assert_eq!(prefix.text_len(), starts.last().map_or(0, |end| end.saturating_sub(1)));
            for (i, &expected) in starts.iter().enumerate() {
                assert_eq!(prefix.prefix_sum(i), expected, "line_start({i})");
            }
            let max_offset = starts.last().copied().unwrap_or(0) + 5;
            for offset in 0..=max_offset {
                let expected_line = starts[..lines.len()].partition_point(|s| *s <= offset).saturating_sub(1);
                let expected_local = offset - starts.get(expected_line).copied().unwrap_or(0);
                assert_eq!(prefix.locate(offset), (expected_line, expected_local), "locate({offset})");
            }
        };

        let mut prefix = PrefixSums::default();
        check(&prefix, &[]);

        prefix.rebuild(&lines);
        check(&prefix, &lines);

        // Grow, shrink, zero-out, and no-op point updates at various indices.
        for (idx, new_len) in [(0, 6), (0, 0), (4, 1), (10, 20), (5, 3), (3, 8), (10, 0)] {
            let old_len = lines[idx].len;
            lines[idx].len = new_len;
            lines[idx].text = "a".repeat(new_len);
            prefix.update(idx, old_len, new_len);
            check(&prefix, &lines);
        }

        // Single-line and empty rebuilds.
        prefix.rebuild(&lines[..1]);
        check(&prefix, &lines[..1]);
        prefix.rebuild(&[]);
        check(&prefix, &[]);
    }

    #[test]
    fn line_start_and_text_len_stay_in_sync_through_edits() {
        let (mut editor, mut projection, mut view) = open_in("first|\n\n😀 second\n\nthird", Unit::Utf16);
        let verify = |projection: &Projection, view: &View| {
            let starts = projection.starts();
            assert_eq!(projection.text_len(), view.len());
            for (i, &expected) in starts.iter().enumerate() {
                assert_eq!(projection.line_start(i), expected);
            }
            for offset in 0..=projection.text_len() {
                let (line, byte) = projection.locate(offset);
                let expected_line =
                    starts[..projection.lines().len()].partition_point(|s| *s <= offset).saturating_sub(1);
                let expected_local = offset - starts[expected_line];
                let expected_byte =
                    projection.unit().to_byte(&projection.lines()[expected_line].text, expected_local);
                assert_eq!((line, byte), (expected_line, expected_byte));
            }
        };
        verify(&projection, &view);
        view.typed(&mut editor, &mut projection, " 😀!");
        verify(&projection, &view);
        view.select(&mut editor, &mut projection, 12, 12);
        view.typed(&mut editor, &mut projection, "\n");
        verify(&projection, &view);
        // Cross-line delete triggers drain + lay_out.
        view.select(&mut editor, &mut projection, 3, 18);
        view.typed(&mut editor, &mut projection, "X");
        verify(&projection, &view);
    }
}
