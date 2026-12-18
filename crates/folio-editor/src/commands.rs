//! Editing commands: what the keys do beyond typing into one block.

use folio_markdown::attr;
use folio_model::{
    AttrValue, Attrs, BlockId, Doc, IdMap, IdSet, Inline, MarkValue, NewBlock, Node, Origin, Parent,
    Position, TextKind, Tree, Unit, kind,
};

use crate::buffer::{BlockBuffer, EditorError};
use crate::callout;
use crate::editor::{Editor, Selection};

type Result<T> = std::result::Result<T, EditorError>;

/// A block, its content and the units of it that a selection covers.
pub(crate) type Part = (BlockId, Inline, std::ops::Range<usize>);

/// Whether there are parts and all of them have the mark.
pub(crate) fn parts_have(parts: &[Part], name: &str) -> bool {
    !parts.is_empty()
        && parts.iter().all(|(_, content, range)| {
            content.units()[range.clone()].iter().all(|unit| unit.marks.contains_key(name))
        })
}

/// The markers of a mark around the caret in a block's text.
struct Markers {
    marker: &'static str,
    caret: usize,
    empty_pair: bool,
    inside: bool,
    /// How many marker characters stand on both sides of the caret.
    pair: usize,
}

/// One block and where it sits.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub(crate) id: BlockId,
    pub(crate) parent: Option<BlockId>,
    /// The index among the parent's children.
    pub(crate) index: u32,
    pub(crate) kind: String,
    pub(crate) attrs: Attrs,
    pub(crate) children: Vec<BlockId>,
}

impl Row {
    pub(crate) fn parent(&self) -> Parent<'_> {
        self.parent.as_ref().map_or(Parent::Root, Parent::Block)
    }

    pub(crate) fn is(&self, kind: &str) -> bool {
        self.kind == kind
    }
}

/// A place a dragged block can go: a parent, `None` for the document,
/// and an index among its children, counted before the block leaves its
/// place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropPlace {
    pub parent: Option<BlockId>,
    pub index: u32,
    /// Whether a drop there moves the block. It does not where the block
    /// is already.
    pub moves: bool,
}

/// The blocks of a document in reading order.
pub(crate) struct Outline {
    pub(crate) rows: Vec<Row>,
    index: IdMap<usize>,
    roots: Vec<usize>,
}

impl Outline {
    pub(crate) fn of(doc: &Doc) -> Self {
        fn walk(
            nodes: &[Node],
            parent: Option<&BlockId>,
            rows: &mut Vec<Row>,
            index: &mut IdMap<usize>,
            roots: &mut Vec<usize>,
        ) {
            for (child_index, node) in nodes.iter().enumerate() {
                let row_index = rows.len();
                if parent.is_none() {
                    roots.push(row_index);
                }
                index.insert(node.id.clone(), row_index);
                rows.push(Row {
                    id: node.id.clone(),
                    parent: parent.cloned(),
                    index: child_index as u32,
                    kind: node.kind.clone(),
                    attrs: node.attrs.clone(),
                    children: node.children.iter().map(|child| child.id.clone()).collect(),
                });
                walk(&node.children, Some(&node.id), rows, index, roots);
            }
        }
        let tree = doc.tree();
        let mut rows = Vec::with_capacity(tree.blocks.len());
        let mut index = IdMap::default();
        let mut roots = Vec::with_capacity(tree.blocks.len());
        walk(&tree.blocks, None, &mut rows, &mut index, &mut roots);
        Outline { rows, index, roots }
    }

    pub(crate) fn find(&self, id: &BlockId) -> Result<usize> {
        self.index.get(id).copied().ok_or_else(|| folio_model::ModelError::UnknownBlock(id.clone()).into())
    }

    /// The block that stands in the flow of the document for a row: the
    /// table for one of its cells or rows, the row itself otherwise.
    fn outer<'a>(&'a self, row: &'a Row) -> &'a Row {
        let mut row = row;
        while row.is(kind::TABLE_CELL) || row.is(kind::TABLE_ROW) {
            match row.parent.as_ref().and_then(|parent| self.row(parent).ok()) {
                Some(parent) => row = parent,
                None => break,
            }
        }
        row
    }

    /// Whether a row is inside the block `ancestor`.
    fn within(&self, row: &Row, ancestor: &BlockId) -> bool {
        let mut up = row.parent.as_ref();
        while let Some(parent) = up {
            if parent == ancestor {
                return true;
            }
            up = self.row(parent).ok().and_then(|row| row.parent.as_ref());
        }
        false
    }

    /// The block a handle on a row moves: the table for one of its cells
    /// or rows, and the quote whose first line the row is, all of it. A
    /// quote is never left without its first block.
    fn handled<'a>(&'a self, row: &'a Row) -> &'a Row {
        let mut row = self.outer(row);
        while row.index == 0 {
            match row.parent.as_ref().and_then(|parent| self.row(parent).ok()) {
                Some(parent) if parent.is(kind::QUOTE) => row = parent,
                _ => break,
            }
        }
        row
    }

    pub(crate) fn row(&self, id: &BlockId) -> Result<&Row> {
        Ok(&self.rows[self.find(id)?])
    }

    /// The sibling at `offset` places from the row, if there is one.
    pub(crate) fn sibling(&self, row: &Row, offset: i64) -> Option<&Row> {
        let index = usize::try_from(i64::from(row.index) + offset).ok()?;
        match &row.parent {
            Some(parent) => {
                let sibling = self.row(parent).ok()?.children.get(index)?;
                self.row(sibling).ok()
            }
            None => self.roots.get(index).map(|&at| &self.rows[at]),
        }
    }
}

/// A single node located directly in a [`Tree`], without building an [`Outline`].
struct Located<'a> {
    node: &'a Node,
    /// Ancestors from root down to the immediate parent, each with its index
    /// among its own parent's children.
    ancestors: Vec<(&'a Node, u32)>,
    index: u32,
}

impl<'a> Located<'a> {
    fn parent_id(&self) -> Option<BlockId> {
        self.ancestors.last().map(|(parent, _)| parent.id.clone())
    }

    fn parent_node(&self) -> Option<(&'a Node, u32)> {
        self.ancestors.last().copied()
    }

    fn grandparent_id(&self) -> Option<BlockId> {
        self.ancestors.len().checked_sub(2).map(|at| self.ancestors[at].0.id.clone())
    }

    fn siblings(&self, tree: &'a Tree) -> &'a [Node] {
        self.ancestors.last().map_or(&tree.blocks, |(parent, _)| &parent.children)
    }

    fn sibling(&self, tree: &'a Tree, offset: i64) -> Option<(&'a Node, u32)> {
        let index = usize::try_from(i64::from(self.index) + offset).ok()?;
        self.siblings(tree).get(index).map(|node| (node, index as u32))
    }

    fn to_row(&self) -> Row {
        Row {
            id: self.node.id.clone(),
            parent: self.ancestors.last().map(|(parent, _)| parent.id.clone()),
            index: self.index,
            kind: self.node.kind.clone(),
            attrs: self.node.attrs.clone(),
            children: self.node.children.iter().map(|child| child.id.clone()).collect(),
        }
    }

    /// The block that stands in the flow of the document for this node:
    /// the table for one of its cells or rows, the node itself otherwise.
    fn outer(&self) -> Located<'a> {
        let mut depth = self.ancestors.len();
        let mut node = self.node;
        let mut index = self.index;
        while node.kind == kind::TABLE_CELL || node.kind == kind::TABLE_ROW {
            let Some(next) = depth.checked_sub(1) else { break };
            (node, index) = self.ancestors[next];
            depth = next;
        }
        Located { node, ancestors: self.ancestors[..depth].to_vec(), index }
    }

    /// The block a handle on this node moves: the table for one of its cells
    /// or rows, and the quote whose first line it is.
    fn handled(&self) -> Located<'a> {
        let mut loc = self.outer();
        while loc.index == 0 {
            if let Some(&(parent, parent_index)) = loc.ancestors.last()
                && parent.kind == kind::QUOTE
            {
                loc.ancestors.pop();
                loc.node = parent;
                loc.index = parent_index;
            } else {
                break;
            }
        }
        loc
    }

    /// The immediately preceding node in reading order, if any.
    fn prev_preorder(&self, tree: &'a Tree) -> Option<&'a Node> {
        if self.index > 0 {
            let mut node = &self.siblings(tree)[self.index as usize - 1];
            while let Some(last) = node.children.last() {
                node = last;
            }
            Some(node)
        } else {
            self.ancestors.last().map(|(parent, _)| *parent)
        }
    }

    /// The immediately following node in reading order, with its parent and index.
    fn next_preorder(&self, tree: &'a Tree) -> Option<Located<'a>> {
        if let Some(first) = self.node.children.first() {
            let mut ancestors = self.ancestors.clone();
            ancestors.push((self.node, self.index));
            return Some(Located { node: first, ancestors, index: 0 });
        }
        let mut cur_index = self.index as usize;
        let mut depth = self.ancestors.len();
        loop {
            let siblings = if depth == 0 { &tree.blocks } else { &self.ancestors[depth - 1].0.children };
            if let Some(next) = siblings.get(cur_index + 1) {
                return Some(Located {
                    node: next,
                    ancestors: self.ancestors[..depth].to_vec(),
                    index: (cur_index + 1) as u32,
                });
            }
            if depth == 0 {
                return None;
            }
            cur_index = self.ancestors[depth - 1].1 as usize;
            depth -= 1;
        }
    }

    /// The next node in reading order that holds text.
    fn next_text_preorder(&self, tree: &'a Tree, doc: &Doc) -> Option<&'a Node> {
        fn first_text<'a>(nodes: &'a [Node], doc: &Doc) -> Option<&'a Node> {
            for node in nodes {
                if text_kind(doc, &node.kind) != TextKind::None {
                    return Some(node);
                }
                if let Some(found) = first_text(&node.children, doc) {
                    return Some(found);
                }
            }
            None
        }
        if let Some(found) = first_text(&self.node.children, doc) {
            return Some(found);
        }
        let mut cur_index = self.index as usize;
        let mut depth = self.ancestors.len();
        loop {
            let siblings = if depth == 0 { &tree.blocks } else { &self.ancestors[depth - 1].0.children };
            if let Some(found) = first_text(&siblings[cur_index + 1..], doc) {
                return Some(found);
            }
            if depth == 0 {
                return None;
            }
            cur_index = self.ancestors[depth - 1].1 as usize;
            depth -= 1;
        }
    }

    /// The previous node in reading order that holds text.
    fn prev_text_preorder(&self, tree: &'a Tree, doc: &Doc) -> Option<&'a Node> {
        fn last_text_in<'a>(nodes: &'a [Node], doc: &Doc) -> Option<&'a Node> {
            for node in nodes.iter().rev() {
                if let Some(found) = last_text_in(&node.children, doc) {
                    return Some(found);
                }
                if text_kind(doc, &node.kind) != TextKind::None {
                    return Some(node);
                }
            }
            None
        }
        let mut cur_index = self.index as usize;
        let mut depth = self.ancestors.len();
        loop {
            let siblings = if depth == 0 { &tree.blocks } else { &self.ancestors[depth - 1].0.children };
            if let Some(found) = last_text_in(&siblings[..cur_index], doc) {
                return Some(found);
            }
            if depth == 0 {
                return None;
            }
            let (parent, parent_index) = self.ancestors[depth - 1];
            if text_kind(doc, &parent.kind) != TextKind::None {
                return Some(parent);
            }
            cur_index = parent_index as usize;
            depth -= 1;
        }
    }
}

fn locate<'a>(tree: &'a Tree, id: &BlockId) -> Result<Located<'a>> {
    fn walk<'a>(
        nodes: &'a [Node],
        id: &BlockId,
        ancestors: &mut Vec<(&'a Node, u32)>,
    ) -> Option<(&'a Node, u32)> {
        for (index, node) in nodes.iter().enumerate() {
            if &node.id == id {
                return Some((node, index as u32));
            }
            if !node.children.is_empty() {
                ancestors.push((node, index as u32));
                if let Some(found) = walk(&node.children, id, ancestors) {
                    return Some(found);
                }
                ancestors.pop();
            }
        }
        None
    }
    let mut ancestors = Vec::new();
    let (node, index) = walk(&tree.blocks, id, &mut ancestors)
        .ok_or_else(|| folio_model::ModelError::UnknownBlock(id.clone()))?;
    Ok(Located { node, ancestors, index })
}

/// The last block with text in a tree, or its root when none has text.
fn last_text(doc: &Doc, id: &BlockId) -> BlockId {
    let tree = doc.tree();
    let Some(mut node) = tree.find(id) else { return id.clone() };
    while text_kind(doc, &node.kind) == TextKind::None {
        match node.children.last() {
            Some(child) => node = child,
            None => break,
        }
    }
    node.id.clone()
}

fn text_kind(doc: &Doc, kind: &str) -> TextKind {
    doc.schema().spec(kind).text
}

/// A new block of the kind that follows `row` when Enter splits it.
fn successor(row: &Row, text: Inline) -> NewBlock {
    let mut block = NewBlock::new(if row.is(kind::LIST_ITEM) { kind::LIST_ITEM } else { kind::PARAGRAPH });
    if row.is(kind::LIST_ITEM) {
        if let Some(ordered) = row.attrs.get(attr::ORDERED) {
            block = block.attr(attr::ORDERED, ordered.clone());
        }
        // A new task starts open.
        if row.attrs.contains_key(attr::CHECKED) {
            block = block.attr(attr::CHECKED, false);
        }
    }
    block.text(text)
}

impl Editor {
    /// The caret as a block and a content offset, and the selection range
    /// in the buffer.
    pub(crate) fn caret(&self) -> Result<(BlockId, u32)> {
        let buffer = self.buffer.as_ref().ok_or(EditorError::NoFocus)?;
        let position = buffer.position(buffer.selection().head);
        Ok((position.block, position.offset))
    }

    pub(crate) fn has_range(&self) -> bool {
        // A range in a fence has no length in the content.
        let in_buffer = self.buffer.as_ref().is_some_and(|buffer| !buffer.selection().range().is_empty());
        in_buffer || self.selection().is_some_and(|selection| !selection.is_caret())
    }

    /// The selection with its ends in reading order.
    pub(crate) fn ordered_selection(&self, outline: &Outline) -> Result<(Position, Position)> {
        let Selection { anchor, head } = self.selection().ok_or(EditorError::NoFocus)?;
        let key =
            |position: &Position| Ok::<_, EditorError>((outline.find(&position.block)?, position.offset));
        Ok(if key(&anchor)? <= key(&head)? { (anchor, head) } else { (head, anchor) })
    }

    /// Move the head of the selection one character back or forward, into
    /// the neighboring block at the edge of this one. With `extend` the
    /// anchor stays where it is. Without it a range collapses to the end
    /// the movement points at.
    pub fn move_caret(&mut self, forward: bool, extend: bool) -> Result<()> {
        self.end_typing();
        let selection = self.selection().ok_or(EditorError::NoFocus)?;
        let buffer = self.buffer.as_ref().ok_or(EditorError::NoFocus)?;
        let (text, own) = (buffer.text(), buffer.selection());
        if !extend && !selection.is_caret() {
            if self.far_anchor.is_none() {
                let range = own.range();
                let caret = if forward { range.end } else { range.start };
                return self.set_selection(crate::BufferSelection::caret(caret));
            }
            let outline = Outline::of(&self.doc);
            let (start, end) = self.ordered_selection(&outline)?;
            return self.place(&Selection::caret(if forward { end } else { start }));
        }
        let next = if forward {
            crate::buffer::next_boundary(text, own.head)
        } else {
            crate::buffer::previous_boundary(text, own.head)
        };
        if let Some(head) = next {
            let buffer = self.buffer.as_mut().ok_or(EditorError::NoFocus)?;
            let anchor = if extend { own.anchor } else { head };
            return buffer.set_selection(&self.doc, crate::BufferSelection { anchor, head }).map(|()| {
                if !extend {
                    self.far_anchor = None;
                }
            });
        }
        // The edge of the block: go on in the next block that has text.
        let tree = self.doc.tree();
        let loc = locate(&tree, &selection.head.block)?;
        let neighbor = if forward {
            loc.next_text_preorder(&tree, &self.doc)
        } else {
            loc.prev_text_preorder(&tree, &self.doc)
        };
        let Some(neighbor) = neighbor else { return Ok(()) };
        let offset = if forward { 0 } else { u32::MAX };
        let head = Position::new(neighbor.id.clone(), offset, folio_model::Affinity::After);
        let anchor = if extend { selection.anchor } else { head.clone() };
        self.place(&Selection { anchor, head })
    }

    /// Select the whole document.
    pub fn select_all(&mut self) -> Result<()> {
        let tree = self.doc.tree();
        // From the first block that is text or a leaf, such as a divider,
        // to the last block.
        let first = tree
            .iter()
            .find(|node| text_kind(&self.doc, &node.kind) != TextKind::None || node.children.is_empty());
        let mut last = tree.blocks.last();
        while let Some(child) = last.and_then(|node| node.children.last()) {
            last = Some(child);
        }
        let (Some(first), Some(last)) = (first, last) else { return Ok(()) };
        self.select(&Selection {
            anchor: Position::new(first.id.clone(), 0, folio_model::Affinity::After),
            head: Position::new(last.id.clone(), u32::MAX, folio_model::Affinity::After),
        })
    }

    /// Whether the caret is in a block that holds no text, such as a
    /// divider. Text pasted there goes into a paragraph behind it.
    fn in_textless_block(&self) -> bool {
        !self.has_range()
            && self.caret().is_ok_and(|(id, _)| {
                self.doc.kind(&id).is_some_and(|kind| text_kind(&self.doc, &kind) == TextKind::None)
            })
    }

    /// Type text over the selection.
    pub fn insert(&mut self, text: &str) -> Result<()> {
        if self.has_range() && self.far_anchor.is_some() {
            self.delete_selection()?;
        }
        // A blank behind an opening marker keeps it from opening, so blanks
        // typed into an empty pair go in front of it.
        let blanks = text.len() - text.trim_start().len();
        if blanks > 0
            && !self.has_range()
            && let Some(opening) = self.empty_pair_opening()?
        {
            self.change(true, |editor| {
                let buffer = editor.buffer.as_mut().ok_or(EditorError::NoFocus)?;
                let caret = buffer.selection().head;
                buffer.replace(&mut editor.doc, caret - opening..caret - opening, &text[..blanks])?;
                buffer.set_selection(&editor.doc, crate::BufferSelection::caret(caret + blanks))
            })?;
            return match &text[blanks..] {
                "" => Ok(()),
                rest => self.insert(rest),
            };
        }
        // The blank and the text behind it are one undo step.
        let spaced = self.ends_callout(text);
        if spaced {
            self.end_typing();
            self.insert(" ")?;
        }
        if self.pair_input(text)? {
            return Ok(());
        }
        // A word and the blanks behind it are one undo group.
        let buffer = self.buffer.as_ref().ok_or(EditorError::NoFocus)?;
        let before = buffer.text()[..buffer.selection().range().start].chars().next_back();
        let starts_word =
            !spaced && before.is_none_or(char::is_whitespace) && !text.starts_with(char::is_whitespace);
        if starts_word {
            self.end_typing();
        }
        self.change(true, |editor| {
            let buffer = editor.buffer.as_mut().ok_or(EditorError::NoFocus)?;
            let range = buffer.selection().range();
            buffer.type_over(&mut editor.doc, range, text)
        })?;
        // One undo brings the prefix of a heading back as text.
        if self.buffer.as_ref().is_some_and(BlockBuffer::reads_as_heading) {
            self.change(false, |editor| {
                editor.buffer.as_mut().ok_or(EditorError::NoFocus)?.settle(&mut editor.doc)
            })?;
        }
        if text.ends_with(' ') {
            self.input_rule()?;
        }
        Ok(())
    }

    /// Whether brackets pair at a place in the buffer: not in a block that
    /// takes no marks and not inside code, where a bracket is meant as
    /// typed.
    fn pairs_at(&self, at: usize) -> bool {
        let Some(buffer) = self.buffer.as_ref().filter(|_| self.auto_pair) else { return false };
        let in_code = buffer.parsed().constructs.iter().any(|construct| {
            matches!(&construct.kind, folio_markdown::ConstructKind::Mark(name) if name == folio_model::mark::CODE)
                && construct.range.start < at
                && at < construct.range.end
        });
        self.is_rich(buffer.block()) && !in_code
    }

    /// Whether `text` typed at a caret would stand right behind the marker
    /// of a callout, which ends it. A fold sign may go there once.
    fn ends_callout(&self, text: &str) -> bool {
        let Some(buffer) = self.buffer.as_ref().filter(|_| self.callouts) else { return false };
        let Some(callout) = callout::header(buffer.text(), buffer.parsed()) else { return false };
        let selection = buffer.selection();
        let at = selection.head;
        let fold = matches!(text, "+" | "-") && buffer.text()[..at].ends_with(']');
        let blank = text.chars().next().is_none_or(char::is_whitespace);
        if selection.anchor != at || at != callout.marker.end || blank || fold {
            return false;
        }
        let tree = self.doc.tree();
        let Ok(loc) = locate(&tree, buffer.block()) else { return false };
        loc.node.kind == kind::PARAGRAPH
            && loc.index == 0
            && loc.parent_node().is_some_and(|(parent, _)| parent.kind == kind::QUOTE)
    }

    /// Handle a typed bracket. An opening one brings its partner or wraps
    /// the selection. A closing one in front of the same bracket steps
    /// over it. Returns whether the key was taken care of.
    fn pair_input(&mut self, text: &str) -> Result<bool> {
        let Some(buffer) = self.buffer.as_ref() else { return Ok(false) };
        let range = buffer.selection().range();
        if !self.pairs_at(range.start) {
            return Ok(false);
        }
        if let Some(closer) = closer_of(text) {
            let inner = buffer.text()[range.clone()].to_owned();
            self.change(true, |editor| {
                let buffer = editor.buffer.as_mut().ok_or(EditorError::NoFocus)?;
                buffer.replace(&mut editor.doc, range.clone(), &format!("{text}{inner}{closer}"))?;
                // The caret between the pair, or the selection as it was.
                let inside = crate::BufferSelection { anchor: range.start + 1, head: range.end + 1 };
                buffer.set_selection(&editor.doc, inside)
            })?;
            return Ok(true);
        }
        let is_closer = matches!(text, ")" | "]" | "}");
        if is_closer && range.is_empty() && buffer.text()[range.start..].starts_with(text) {
            let buffer = self.buffer.as_mut().ok_or(EditorError::NoFocus)?;
            buffer.set_selection(&self.doc, crate::BufferSelection::caret(range.start + 1))?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Delete an empty pair of brackets with one key: Backspace between
    /// the two, or Delete in front of them.
    fn pair_delete(&mut self, forward: bool) -> Result<bool> {
        let Some(buffer) = self.buffer.as_ref().filter(|_| !self.has_range()) else { return Ok(false) };
        let (text, caret) = (buffer.text(), buffer.selection().head);
        let start = if forward { caret } else { caret.saturating_sub(1) };
        let is_pair = matches!(text.as_bytes().get(start..start + 2), Some(b"()" | b"[]" | b"{}"));
        if !is_pair || (!forward && caret == 0) || !self.pairs_at(start + 1) {
            return Ok(false);
        }
        self.change(true, |editor| {
            let buffer = editor.buffer.as_mut().ok_or(EditorError::NoFocus)?;
            buffer.replace(&mut editor.doc, start..start + 2, "")
        })?;
        Ok(true)
    }

    /// Delete the selection, or the character before the caret. At the
    /// start of a block this turns the block into something plainer or
    /// joins it to the block before.
    pub fn backspace(&mut self) -> Result<()> {
        if self.has_range() {
            return self.delete_selection();
        }
        if self.pair_delete(false)? {
            return Ok(());
        }
        let buffer = self.buffer.as_ref().ok_or(EditorError::NoFocus)?;
        // Right behind a heading's prefix counts as the start, so one key
        // still turns the heading into a paragraph. So does the empty line
        // between the fences of empty code.
        let head = buffer.selection().head;
        let start = buffer.content_start();
        let at_start = head == start && (!buffer.is_fenced() || start == buffer.content_end());
        if head > 0 && !at_start {
            return self.change(true, |editor| {
                let buffer = editor.buffer.as_mut().ok_or(EditorError::NoFocus)?;
                buffer.backspace(&mut editor.doc)
            });
        }
        self.change(false, Self::backspace_at_start)
    }

    fn backspace_at_start(&mut self) -> Result<()> {
        let (id, _) = self.caret()?;
        let (row, parent_info, outdent_siblings, previous, drop_next) = {
            let tree = self.doc.tree();
            let loc = locate(&tree, &id)?;
            let row = loc.to_row();
            let parent_info = loc.parent_node().map(|(parent, parent_index)| {
                (
                    parent.id.clone(),
                    parent.kind.clone(),
                    parent_index,
                    parent.children.len(),
                    loc.grandparent_id(),
                )
            });
            let outdent_siblings = if row.is(kind::LIST_ITEM)
                && parent_info.as_ref().is_some_and(|(_, kind, ..)| kind == kind::LIST_ITEM)
            {
                let schema = self.doc.schema();
                let own_children = &schema.spec(&row.kind).children;
                loc.parent_node()
                    .map(|(parent, _)| {
                        parent.children[row.index as usize + 1..]
                            .iter()
                            .filter(|sibling| schema.accepts(own_children, &sibling.kind))
                            .map(|sibling| sibling.id.clone())
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let previous = loc.prev_preorder(&tree).map(|prev| {
                (prev.id.clone(), prev.kind.clone(), prev.children.is_empty(), prev.text.clone())
            });
            let drop_next = if previous.is_none()
                && text_kind(&self.doc, &row.kind) == TextKind::Rich
                && !row.is(kind::TABLE_CELL)
                && row.children.is_empty()
                && loc.node.text.is_empty()
            {
                loc.next_text_preorder(&tree, &self.doc).map(|next| next.id.clone())
            } else {
                None
            };
            (row, parent_info, outdent_siblings, previous, drop_next)
        };

        // A cell stays a cell. Joining it to its neighbor would take the
        // table apart. An empty table goes as a whole.
        if row.is(kind::TABLE_CELL) {
            let outline = Outline::of(&self.doc);
            return self.remove_empty_table(&outline).map(drop);
        }
        if row.is(kind::HEADING) {
            return self.turn_into_at(&row, kind::PARAGRAPH, Attrs::new());
        }
        if (row.is(kind::CODE_BLOCK) || row.is(kind::MATH))
            && self.doc.inline(&id).is_some_and(|code| code.is_empty())
        {
            return self.turn_into_at(&row, kind::PARAGRAPH, Attrs::new());
        }
        if row.is(kind::LIST_ITEM) {
            return match parent_info {
                Some((_, kind, parent_index, _, grandparent)) if kind == kind::LIST_ITEM => {
                    self.outdent_block(&id, grandparent, parent_index, outdent_siblings)
                }
                _ => self.turn_into_at(&row, kind::PARAGRAPH, Attrs::new()),
            };
        }
        if let Some((quote_id, _, quote_index, quote_len, grandparent)) =
            parent_info.filter(|(_, kind, ..)| kind == kind::QUOTE && row.index == 0)
        {
            // The first block of a quote leaves the quote.
            let target = grandparent.as_ref().map_or(Parent::Root, Parent::Block);
            self.doc.edit(Origin::Local, |edit| {
                edit.move_block(&id, target, quote_index)?;
                if quote_len == 1 {
                    edit.remove_block(&quote_id)?;
                }
                Ok::<_, EditorError>(())
            })?;
            return self.place_caret(&id, 0);
        }
        let Some((prev_id, prev_kind, prev_children_empty, prev_text)) = previous else {
            // An empty block that opens the document goes, so a line that
            // was put above a table or code can be taken back.
            if let Some(next) = drop_next {
                self.doc.edit(Origin::Local, |edit| edit.remove_block(&id))?;
                self.place_caret(&next, 0)?;
            }
            return Ok(());
        };
        let own = self.doc.inline(&id).unwrap_or_default();
        if prev_kind == kind::TABLE_CELL {
            // Behind a table: into its last cell, and an empty block goes.
            if own.is_empty() && row.children.is_empty() {
                self.doc.edit(Origin::Local, |edit| edit.remove_block(&id))?;
            }
            return self.place_caret(&prev_id, u32::MAX);
        }
        match text_kind(&self.doc, &prev_kind) {
            // A divider or an empty quote in front goes away.
            TextKind::None => {
                if prev_children_empty {
                    self.doc.edit(Origin::Local, |edit| edit.remove_block(&prev_id))?;
                }
                self.place_caret(&id, 0)
            }
            TextKind::Plain => {
                if own.is_empty() && row.children.is_empty() {
                    self.doc.edit(Origin::Local, |edit| edit.remove_block(&id))?;
                }
                self.place_caret(&prev_id, u32::MAX)
            }
            TextKind::Rich => {
                let mut joined = prev_text;
                let seam = joined.len();
                joined.append(&own);
                self.doc.edit(Origin::Local, |edit| {
                    edit.set_inline(&prev_id, &joined)?;
                    remove_keeping_children(edit, &row)
                })?;
                self.place_caret(&prev_id, seam)
            }
        }
    }

    /// Delete the selection, or the character behind the caret. At the end
    /// of a block this joins the next block to it.
    pub fn delete(&mut self) -> Result<()> {
        if self.has_range() {
            return self.delete_selection();
        }
        if self.pair_delete(true)? {
            return Ok(());
        }
        let buffer = self.buffer.as_ref().ok_or(EditorError::NoFocus)?;
        if buffer.selection().head < buffer.text().len() {
            return self.change(true, |editor| {
                let buffer = editor.buffer.as_mut().ok_or(EditorError::NoFocus)?;
                buffer.delete(&mut editor.doc)
            });
        }
        self.change(false, |editor| {
            let (id, offset) = editor.caret()?;
            let (row_kind, row_text, next_info, drop_next) = {
                let tree = editor.doc.tree();
                let loc = locate(&tree, &id)?;
                if loc.node.kind == kind::TABLE_CELL {
                    (loc.node.kind.clone(), Inline::new(), None, None)
                } else {
                    let next_info = loc.next_preorder(&tree).map(|next| {
                        let next_row = next.to_row();
                        let next_text = next.node.text.clone();
                        (next_row, next_text)
                    });
                    let drop_next = if text_kind(&editor.doc, &loc.node.kind) == TextKind::Rich
                        && loc.node.children.is_empty()
                        && loc.node.text.is_empty()
                    {
                        loc.next_text_preorder(&tree, &editor.doc).map(|next| next.id.clone())
                    } else {
                        None
                    };
                    (loc.node.kind.clone(), loc.node.text.clone(), next_info, drop_next)
                }
            };
            if row_kind == kind::TABLE_CELL {
                let outline = Outline::of(&editor.doc);
                editor.remove_empty_table(&outline)?;
                return Ok(());
            }
            let Some((next_row, next_text)) = next_info else { return Ok(()) };
            // Nothing is joined into a cell or out of one.
            if next_row.is(kind::TABLE_CELL) {
                return Ok(());
            }
            // An empty block in front of something its text cannot join,
            // such as a table or code, goes.
            let next_kind = text_kind(&editor.doc, &next_row.kind);
            let joins = matches!(next_kind, TextKind::Rich)
                || (next_kind == TextKind::None && next_row.children.is_empty());
            if !joins && let Some(next_id) = drop_next {
                editor.doc.edit(Origin::Local, |edit| edit.remove_block(&id))?;
                return editor.place_caret(&next_id, 0);
            }
            match next_kind {
                TextKind::None if next_row.children.is_empty() => {
                    editor.doc.edit(Origin::Local, |edit| edit.remove_block(&next_row.id))?;
                }
                TextKind::Rich if text_kind(&editor.doc, &row_kind) == TextKind::Rich => {
                    let mut joined = row_text;
                    joined.append(&next_text);
                    editor.doc.edit(Origin::Local, |edit| {
                        // The next block may be a child of this one, so
                        // its own children move out before the text does.
                        remove_keeping_children(edit, &next_row)?;
                        edit.set_inline(&id, &joined)?;
                        Ok::<_, EditorError>(())
                    })?;
                }
                _ => {}
            }
            editor.place_caret(&id, offset)
        })
    }

    /// Delete what is selected. Across blocks, the first block keeps its
    /// start and takes the end of the last one. The blocks between go.
    pub fn delete_selection(&mut self) -> Result<()> {
        if !self.has_range() {
            return Ok(());
        }
        self.change(false, |editor| {
            let in_buffer = |editor: &mut Editor| {
                let buffer = editor.buffer.as_mut().ok_or(EditorError::NoFocus)?;
                let range = buffer.selection().range();
                buffer.delete_range(&mut editor.doc, range)
            };
            // In one block only a document of that one block, other than a
            // paragraph, needs more than its text deleted.
            let one_block = editor.far_anchor.is_none();
            let can_use_buffer = {
                let tree = editor.doc.tree();
                tree.blocks.len() > 1 || tree.blocks.first().is_some_and(|root| root.kind == kind::PARAGRAPH)
            };
            if one_block && can_use_buffer {
                return in_buffer(editor);
            }
            let outline = Outline::of(&editor.doc);
            let (start, end) = editor.ordered_selection(&outline)?;
            let (first, last) = (outline.find(&start.block)?, outline.find(&end.block)?);
            let len = |at: usize| editor.doc.inline(&outline.rows[at].id).map_or(0, |text| text.len());
            let has_text = |row: &Row| text_kind(&editor.doc, &row.kind) != TextKind::None;
            // The selection takes the whole document when it runs from the
            // start of the first text to the end of the last block.
            let ancestors: Vec<&BlockId> = std::iter::successors(Some(&outline.rows[first]), |row| {
                row.parent.as_ref().and_then(|parent| outline.row(parent).ok())
            })
            .map(|row| &row.id)
            .collect();
            let whole = (0..first).all(|at| ancestors.contains(&&outline.rows[at].id) && len(at) == 0)
                && last + 1 == outline.rows.len()
                && start.offset == 0
                && end.offset >= len(last);
            // In an empty block every selection maps to its start, so one
            // over its markers stays a buffer edit.
            if one_block && (!whole || len(last) == 0) {
                return in_buffer(editor);
            }
            // A table the selection covers end to end goes like any block.
            // One it only reaches into keeps its cells, and only text goes,
            // since removing cells would leave rows of different lengths.
            let mut covered = (first, last);
            for (at, span, whole_table) in editor.reached_tables(&outline, &start, &end)? {
                if !whole_table {
                    return editor.delete_text_only(&outline, &start, &end);
                }
                covered = (covered.0.min(at), covered.1.max(span));
            }
            let (first, last) = if whole { (0, outline.rows.len() - 1) } else { covered };
            // The block that keeps the start of the first block and the end
            // of the last. A selection that starts in a block without text,
            // such as a divider, takes that block along, and the last block
            // keeps what follows the selection. Without such a block an
            // empty paragraph takes the place of the selection.
            let keeps = |row: &Row| has_text(row) && !row.is(kind::TABLE_CELL);
            let kept = if whole {
                None
            } else if keeps(&outline.rows[first]) {
                Some((first, start.clone()))
            } else if keeps(&outline.rows[last]) {
                Some((last, Position::new(end.block.clone(), 0, start.affinity)))
            } else {
                None
            };
            let joined = kept.as_ref().map(|(keep, start)| {
                let mut joined = editor.doc.inline(&start.block).unwrap_or_default().slice(0..start.offset);
                joined.append(&editor.doc.inline(&end.block).unwrap_or_default().slice(end.offset..u32::MAX));
                if text_kind(&editor.doc, &outline.rows[*keep].kind) != TextKind::Rich {
                    joined = joined.without_marks();
                }
                joined
            });
            let gone_set: IdSet = outline.rows[first..=last]
                .iter()
                .filter(|row| kept.as_ref().is_none_or(|(_, start)| row.id != start.block))
                .map(|row| row.id.clone())
                .collect();
            // Blocks behind the selection whose parent goes away. They
            // follow the block that stays, in their old order.
            let orphans = outline.rows[last + 1..]
                .iter()
                .filter(|row| row.parent.as_ref().is_some_and(|parent| gone_set.contains(parent)));
            // Root-most gone blocks; their descendants go with them in one batch.
            let gone_roots: Vec<BlockId> = outline.rows[first..=last]
                .iter()
                .filter(|row| {
                    gone_set.contains(&row.id)
                        && !row.parent.as_ref().is_some_and(|parent| gone_set.contains(parent))
                })
                .map(|row| row.id.clone())
                .collect();
            // What stays takes the place where the selection starts, since
            // the parent of the last block may go.
            let home = &outline.rows[first];
            let caret = editor.doc.edit(Origin::Local, |edit| {
                let caret = match &kept {
                    Some((keep, start)) => {
                        if *keep != first {
                            edit.move_block(&start.block, home.parent(), home.index)?;
                        }
                        start.clone()
                    }
                    None => {
                        let paragraph =
                            edit.insert_block(home.parent(), home.index, NewBlock::new(kind::PARAGRAPH))?;
                        Position::new(paragraph, 0, folio_model::Affinity::After)
                    }
                };
                for (offset, orphan) in orphans.enumerate() {
                    edit.move_block(&orphan.id, home.parent(), home.index + 1 + offset as u32)?;
                }
                if !gone_roots.is_empty() {
                    edit.remove_blocks(&gone_roots)?;
                }
                if let Some(joined) = &joined {
                    edit.set_inline(&caret.block, joined)?;
                }
                Ok::<_, EditorError>(caret)
            })?;
            editor.place_caret(&caret.block, caret.offset)
        })
    }

    /// The tables a selection across blocks reaches: the row of each, the
    /// row of its last cell, and whether the selection takes it from the
    /// start of its first cell to the end of its last.
    fn reached_tables(
        &self,
        outline: &Outline,
        start: &Position,
        end: &Position,
    ) -> Result<Vec<(usize, usize, bool)>> {
        let (first, last) = (outline.find(&start.block)?, outline.find(&end.block)?);
        let len = |at: usize| self.doc.inline(&outline.rows[at].id).map_or(0, |text| text.len());
        let from_start = |at: usize| first < at || (first == at && start.offset == 0);
        let to_end = |at: usize| last > at || (last == at && end.offset >= len(at));
        let tables = outline.rows.iter().enumerate().filter(|(_, row)| row.is(kind::TABLE));
        Ok(tables
            .filter_map(|(at, _)| {
                let span = at
                    + outline.rows[at + 1..].iter().take_while(|row| outline.outer(row).id != row.id).count();
                if span < first || at > last {
                    return None;
                }
                let mut cells = (at..=span).filter(|&cell| outline.rows[cell].is(kind::TABLE_CELL));
                let (head, tail) = (cells.next(), cells.next_back());
                let whole = head.is_none_or(from_start) && tail.or(head).is_none_or(to_end);
                Some((at, span, whole))
            })
            .collect())
    }

    /// Delete the text of a selection that reaches into a table, and leave
    /// every block where it is.
    fn delete_text_only(&mut self, outline: &Outline, start: &Position, end: &Position) -> Result<()> {
        let (first, last) = (outline.find(&start.block)?, outline.find(&end.block)?);
        let mut kept: Vec<(&BlockId, Inline)> = Vec::new();
        for (at, row) in outline.rows.iter().enumerate().take(last + 1).skip(first) {
            let Some(content) = edit_text(&self.doc, row) else { continue };
            let from = if at == first { start.offset } else { 0 };
            let to = if at == last { end.offset } else { u32::MAX };
            let mut rest = content.slice(0..from);
            rest.append(&content.slice(to..u32::MAX));
            kept.push((&row.id, rest));
        }
        self.doc.edit(Origin::Local, |edit| {
            kept.iter().try_for_each(|(id, content)| edit.set_inline(id, content))
        })?;
        self.place_caret(&start.block, start.offset)
    }

    /// Break the line at the caret inside its block, which Markdown writes
    /// as a soft break. A heading holds one line, so there it splits the
    /// block like Enter.
    pub fn line_break(&mut self) -> Result<()> {
        if self.has_range() {
            self.delete_selection()?;
        }
        let (id, _) = self.caret()?;
        let heading = locate(&self.doc.tree(), &id)?.node.kind == kind::HEADING;
        if heading { self.enter() } else { self.insert("\n") }
    }

    /// Split the block at the caret, or leave a list or quote from an
    /// empty block.
    pub fn enter(&mut self) -> Result<()> {
        if self.has_range() {
            self.delete_selection()?;
        }
        self.change(false, |editor| {
            let (id, offset) = editor.caret()?;
            let (row, content, parent_info, outdent_siblings) = {
                let tree = editor.doc.tree();
                let loc = locate(&tree, &id)?;
                let row = loc.to_row();
                let content = loc.node.text.clone();
                let parent_info = loc.parent_node().map(|(parent, parent_index)| {
                    (parent.kind.clone(), parent_index, parent.children.len(), loc.grandparent_id())
                });
                let outdent_siblings = if row.is(kind::LIST_ITEM)
                    && content.is_empty()
                    && row.children.is_empty()
                    && parent_info.as_ref().is_some_and(|(kind, ..)| kind == kind::LIST_ITEM)
                {
                    let schema = editor.doc.schema();
                    let own_children = &schema.spec(&row.kind).children;
                    loc.parent_node()
                        .map(|(parent, _)| {
                            parent.children[row.index as usize + 1..]
                                .iter()
                                .filter(|sibling| schema.accepts(own_children, &sibling.kind))
                                .map(|sibling| sibling.id.clone())
                                .collect()
                        })
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                (row, content, parent_info, outdent_siblings)
            };
            if row.is(kind::TABLE_CELL) {
                let outline = Outline::of(&editor.doc);
                if let Some(place) = editor.table_place(&outline) {
                    return editor.table_enter(&place);
                }
            }
            if text_kind(&editor.doc, &row.kind) != TextKind::Rich {
                let buffer = editor.buffer.as_mut().ok_or(EditorError::NoFocus)?;
                let range = buffer.selection().range();
                let divider = buffer.is_divider();
                if (buffer.is_fenced() && range.start == buffer.text().len()) || (divider && range.end > 0) {
                    return editor.paragraph_after_at(row.parent(), row.index);
                }
                if (buffer.is_fenced() || divider) && range.end == 0 {
                    let new = editor.doc.edit(Origin::Local, |edit| {
                        edit.insert_block(row.parent(), row.index, NewBlock::new(kind::PARAGRAPH))
                    })?;
                    return editor.place_caret(&new, 0);
                }
                // A third Enter at the end of code leaves the block and
                // takes the two empty lines with it.
                let end = buffer.content_end();
                let code = &buffer.text()[buffer.content_start()..end];
                if buffer.is_fenced() && range.start == end && code.ends_with("\n\n") {
                    buffer.replace(&mut editor.doc, end - 2..end, "")?;
                    return editor.paragraph_after_at(row.parent(), row.index);
                }
                // Code and cells take the line break as text.
                return buffer.replace(&mut editor.doc, range, "\n");
            }

            if row.is(kind::PARAGRAPH) {
                let typed = editor.buffer.as_ref().map_or("", |buffer| buffer.text());
                // A fence is three backticks and at most one word, the
                // language. Anything longer is text that happens to start
                // with backticks and must not be thrown away.
                let is_info = |info: &&str| info.chars().all(|c| c.is_alphanumeric() || "_+#.-".contains(c));
                let at_end =
                    editor.buffer.as_ref().is_some_and(|buffer| buffer.selection().head == typed.len());
                if at_end {
                    if let Some(info) = typed.strip_prefix("```").filter(is_info) {
                        let mut attrs = Attrs::new();
                        let info = info.trim();
                        if !info.is_empty() {
                            attrs.insert(attr::INFO.to_owned(), AttrValue::Str(info.to_owned()));
                        }
                        editor.doc.edit(Origin::Local, |edit| edit.set_inline(&id, &Inline::new()))?;
                        return editor.turn_into_at(&row, kind::CODE_BLOCK, attrs);
                    }
                    // Two dollar signs start a formula.
                    if typed == "$$" {
                        editor.doc.edit(Origin::Local, |edit| edit.set_inline(&id, &Inline::new()))?;
                        return editor.turn_into_at(&row, kind::MATH, Attrs::new());
                    }
                    if typed.trim().starts_with('|') {
                        let typed = typed.to_owned();
                        if editor.table_from_line(&row, &typed)? {
                            return Ok(());
                        }
                    }
                }
            }

            if content.is_empty() && row.children.is_empty() {
                // Enter on an empty block steps out of what holds it.
                match parent_info {
                    Some((parent_kind, parent_index, _, grandparent))
                        if row.is(kind::LIST_ITEM) && parent_kind == kind::LIST_ITEM =>
                    {
                        return editor.outdent_block(&id, grandparent, parent_index, outdent_siblings);
                    }
                    _ if row.is(kind::LIST_ITEM) => {
                        return editor.turn_into_at(&row, kind::PARAGRAPH, Attrs::new());
                    }
                    Some((quote_kind, quote_index, quote_len, grandparent))
                        if quote_kind == kind::QUOTE && row.index as usize == quote_len - 1 =>
                    {
                        let target = grandparent.as_ref().map_or(Parent::Root, Parent::Block);
                        editor
                            .doc
                            .edit(Origin::Local, |edit| edit.move_block(&id, target, quote_index + 1))?;
                        return editor.place_caret(&id, 0);
                    }
                    _ => {}
                }
            }

            let head = content.slice(0..offset);
            let tail = content.slice(offset..u32::MAX);
            let caret = editor.doc.edit(Origin::Local, |edit| {
                if row.children.is_empty() || !row.is(kind::LIST_ITEM) {
                    edit.set_inline(&id, &head)?;
                    edit.insert_block(row.parent(), row.index + 1, successor(&row, tail))
                } else if tail.is_empty() {
                    // Behind an item with children, the new item is the
                    // first child, which is the line below.
                    edit.insert_block(Parent::Block(&id), 0, successor(&row, tail))
                } else {
                    // The children stay with the second half, so the first
                    // half goes in front as a new item.
                    let mut before = successor(&row, head);
                    before.attrs = row.attrs.clone();
                    edit.insert_block(row.parent(), row.index, before)?;
                    edit.set_attr(&id, attr::START, None)?;
                    edit.set_inline(&id, &tail)?;
                    Ok(id.clone())
                }
            })?;
            editor.place_caret(&caret, 0)
        })
    }

    /// Start a new paragraph behind the block that has the caret, whatever
    /// the block is. This is the way out of a code block or a table. At the
    /// end of a paragraph or heading that ends a quote it goes behind the quote.
    pub fn exit_block(&mut self) -> Result<()> {
        self.change(false, |editor| {
            let (id, offset) = editor.caret()?;
            let (parent, index) = {
                let tree = editor.doc.tree();
                let loc = locate(&tree, &id)?.outer();
                let at_end = (loc.node.kind == kind::PARAGRAPH || loc.node.kind == kind::HEADING)
                    && offset == loc.node.text.len();
                match loc.parent_node() {
                    Some((quote, quote_index))
                        if quote.kind == kind::QUOTE && at_end && loc.sibling(&tree, 1).is_none() =>
                    {
                        (loc.grandparent_id(), quote_index)
                    }
                    _ => (loc.parent_id(), loc.index),
                }
            };
            editor.paragraph_after_at(parent.as_ref().map_or(Parent::Root, Parent::Block), index)
        })
    }

    /// Start a new paragraph in front of the block that has the caret. This
    /// is how text gets above a code block or a table that opens the
    /// document. On the first line of a quote it goes in front of the
    /// quote, and of every quote around it that starts there, so a callout
    /// keeps its marker.
    pub fn open_above(&mut self) -> Result<()> {
        self.change(false, |editor| {
            let (id, _) = editor.caret()?;
            let (parent, index) = {
                let tree = editor.doc.tree();
                let loc = locate(&tree, &id)?.handled();
                (loc.parent_id(), loc.index)
            };
            let target = parent.as_ref().map_or(Parent::Root, Parent::Block);
            let new = editor.doc.edit(Origin::Local, |edit| {
                edit.insert_block(target, index, NewBlock::new(kind::PARAGRAPH))
            })?;
            editor.place_caret(&new, 0)
        })
    }

    /// Put the caret at the start of the paragraph that opens the document,
    /// and when the document opens with another block, put an empty
    /// paragraph in front of it first. A host runs this to go from a title
    /// into the note.
    pub fn open_start(&mut self) -> Result<()> {
        self.change(false, |editor| {
            let first = editor.doc.tree().blocks.first().map(|node| (node.id.clone(), node.kind.clone()));
            let id = match first {
                Some((id, kind)) if kind == kind::PARAGRAPH => id,
                _ => editor.doc.edit(Origin::Local, |edit| {
                    edit.insert_block(Parent::Root, 0, NewBlock::new(kind::PARAGRAPH))
                })?,
            };
            editor.place_caret(&id, 0)
        })
    }

    fn paragraph_after_at(&mut self, parent: Parent<'_>, index: u32) -> Result<()> {
        let new = self.doc.edit(Origin::Local, |edit| {
            edit.insert_block(parent, index + 1, NewBlock::new(kind::PARAGRAPH))
        })?;
        self.place_caret(&new, 0)
    }

    /// Whether the caret is in the last block that has text. A table is
    /// one block here.
    pub fn in_last_block(&self) -> bool {
        self.at_edge(false)
    }

    /// Whether the caret is in the first block that has text.
    pub fn in_first_block(&self) -> bool {
        self.at_edge(true)
    }

    fn at_edge(&self, first: bool) -> bool {
        let Ok((id, _)) = self.caret() else { return false };
        let tree = self.doc.tree();
        fn find_edge<'a>(
            nodes: &'a [Node],
            outer: Option<&'a Node>,
            doc: &Doc,
            first: bool,
        ) -> Option<&'a Node> {
            if first {
                for node in nodes {
                    let node_outer = match outer {
                        Some(outer) if node.kind == kind::TABLE_CELL || node.kind == kind::TABLE_ROW => outer,
                        _ => node,
                    };
                    if text_kind(doc, &node.kind) != TextKind::None {
                        return Some(node_outer);
                    }
                    if let Some(found) = find_edge(&node.children, Some(node_outer), doc, true) {
                        return Some(found);
                    }
                }
            } else {
                for node in nodes.iter().rev() {
                    let node_outer = match outer {
                        Some(outer) if node.kind == kind::TABLE_CELL || node.kind == kind::TABLE_ROW => outer,
                        _ => node,
                    };
                    if let Some(found) = find_edge(&node.children, Some(node_outer), doc, false) {
                        return Some(found);
                    }
                    if text_kind(doc, &node.kind) != TextKind::None {
                        return Some(node_outer);
                    }
                }
            }
            None
        }
        fn has_same_outer(outer: &Node, id: &BlockId) -> bool {
            if &outer.id == id {
                return true;
            }
            outer.children.iter().any(|child| {
                (child.kind == kind::TABLE_ROW || child.kind == kind::TABLE_CELL) && has_same_outer(child, id)
            })
        }
        let Some(edge_outer) = find_edge(&tree.blocks, None, &self.doc, first) else { return false };
        has_same_outer(edge_outer, &id)
    }

    /// The selection as it was, after blocks moved. Their ids and texts are
    /// the same, so the positions still hold.
    pub(crate) fn keep_selection(&mut self, selection: Option<Selection>) -> Result<()> {
        match selection {
            Some(selection) => self.place(&selection),
            None => Ok(()),
        }
    }

    /// The blocks a tree command acts on: the block with the caret, or the
    /// outermost blocks of a selection across blocks. They are returned
    /// only when they are siblings.
    fn selected_roots(&self, outline: &Outline) -> Result<Vec<Row>> {
        let (start, end) = self.ordered_selection(outline)?;
        let (first, last) = (outline.find(&start.block)?, outline.find(&end.block)?);
        let range = &outline.rows[first..=last];
        let roots: Vec<Row> = range
            .iter()
            .filter(|row| {
                !row.parent
                    .as_ref()
                    .and_then(|parent| outline.find(parent).ok())
                    .is_some_and(|at| (first..=last).contains(&at))
            })
            .cloned()
            .collect();
        let siblings = roots.windows(2).all(|pair| pair[0].parent == pair[1].parent);
        Ok(if siblings { roots } else { Vec::new() })
    }

    /// Make the block the last child of the block before it. With a
    /// selection across blocks, all of them move.
    pub fn indent(&mut self) -> Result<()> {
        self.change(false, |editor| {
            let selection = editor.selection();
            let outline = Outline::of(&editor.doc);
            // In a table the key goes from cell to cell.
            if let Some(place) = editor.table_place(&outline) {
                return editor.table_step(&place, true);
            }
            let roots = editor.selected_roots(&outline)?;
            let Some(previous) = roots.first().and_then(|row| outline.sibling(row, -1)) else {
                return Ok(());
            };
            let schema = editor.doc.schema().clone();
            let accepted = &schema.spec(&previous.kind).children;
            if !roots.iter().all(|row| schema.accepts(accepted, &row.kind)) {
                return Ok(());
            }
            editor.doc.edit(Origin::Local, |edit| {
                roots
                    .iter()
                    .try_for_each(|row| edit.move_block(&row.id, Parent::Block(&previous.id), u32::MAX))
            })?;
            editor.keep_selection(selection)
        })
    }

    /// Move the block out of its parent, to right behind it. With a
    /// selection across blocks, all of them move.
    pub fn outdent(&mut self) -> Result<()> {
        self.change(false, |editor| {
            let selection = editor.selection();
            let outline = Outline::of(&editor.doc);
            if let Some(place) = editor.table_place(&outline) {
                return editor.table_step(&place, false);
            }
            let roots = editor.selected_roots(&outline)?;
            let Some((last, others)) = roots.split_last() else { return Ok(()) };
            let Some(parent) = last.parent.as_ref().and_then(|parent| outline.row(parent).ok()) else {
                return Ok(());
            };
            // The last one takes the siblings below it along. The others
            // then go in front of it, back to front.
            editor.outdent_row(&outline, last)?;
            editor.doc.edit(Origin::Local, |edit| {
                others
                    .iter()
                    .rev()
                    .try_for_each(|row| edit.move_block(&row.id, parent.parent(), parent.index + 1))
            })?;
            editor.keep_selection(selection)
        })
    }

    fn outdent_block(
        &mut self,
        id: &BlockId,
        grandparent: Option<BlockId>,
        parent_index: u32,
        siblings: Vec<BlockId>,
    ) -> Result<()> {
        let target = grandparent.as_ref().map_or(Parent::Root, Parent::Block);
        self.doc.edit(Origin::Local, |edit| {
            // The siblings below come along as children, so every line
            // stays where it was on the screen.
            for sibling in &siblings {
                edit.move_block(sibling, Parent::Block(id), u32::MAX)?;
            }
            edit.move_block(id, target, parent_index + 1)?;
            Ok::<_, EditorError>(())
        })?;
        self.place_caret(id, 0)
    }

    fn outdent_row(&mut self, outline: &Outline, row: &Row) -> Result<()> {
        let Some(parent) = row.parent.as_ref().and_then(|parent| outline.row(parent).ok()) else {
            return Ok(());
        };
        let schema = self.doc.schema().clone();
        let own_children = &schema.spec(&row.kind).children;
        self.doc.edit(Origin::Local, |edit| {
            // The siblings below come along as children, so every line
            // stays where it was on the screen.
            for sibling in &parent.children[row.index as usize + 1..] {
                let kind = outline.row(sibling)?.kind.clone();
                if schema.accepts(own_children, &kind) {
                    edit.move_block(sibling, Parent::Block(&row.id), u32::MAX)?;
                }
            }
            edit.move_block(&row.id, parent.parent(), parent.index + 1)?;
            Ok::<_, EditorError>(())
        })?;
        self.place_caret(&row.id, 0)
    }

    /// Swap the block with the sibling before it.
    pub fn move_up(&mut self) -> Result<()> {
        self.move_by(-1)
    }

    /// Swap the block with the sibling behind it.
    pub fn move_down(&mut self) -> Result<()> {
        self.move_by(1)
    }

    fn move_by(&mut self, offset: i64) -> Result<()> {
        self.change(false, |editor| {
            let (id, caret) = editor.caret()?;
            let target = {
                let tree = editor.doc.tree();
                let loc = locate(&tree, &id)?;
                // A cell does not change places with its neighbor.
                if loc.node.kind == kind::TABLE_CELL {
                    None
                } else {
                    loc.sibling(&tree, offset).map(|(_, other_index)| (loc.parent_id(), other_index))
                }
            };
            let Some((parent, other_index)) = target else { return Ok(()) };
            let parent = parent.as_ref().map_or(Parent::Root, Parent::Block);
            editor.doc.edit(Origin::Local, |edit| edit.move_block(&id, parent, other_index))?;
            editor.place_caret(&id, caret)
        })
    }

    /// The block a handle on `block` moves. Rows and cells stay in their
    /// table.
    fn movable_row<'a>(&self, outline: &'a Outline, block: &BlockId) -> Option<&'a Row> {
        let row = outline.row(block).ok()?;
        (!row.is(kind::TABLE_ROW) && !row.is(kind::TABLE_CELL)).then(|| outline.handled(row))
    }

    /// The index `row` would get in `parent`, with `index` counted before
    /// the row leaves its place. `None` when it cannot go there: into
    /// itself, or into a parent that does not take it.
    fn place_in(&self, outline: &Outline, row: &Row, parent: Option<&BlockId>, index: u32) -> Option<u32> {
        let mut up = parent;
        while let Some(id) = up {
            if id == &row.id {
                return None;
            }
            up = outline.row(id).ok()?.parent.as_ref();
        }
        let schema = self.doc.schema();
        let rule = match parent {
            Some(parent) => &schema.spec(&outline.row(parent).ok()?.kind).children,
            None => schema.root(),
        };
        if !schema.accepts(rule, &row.kind) {
            return None;
        }
        Some(if row.parent.as_ref() == parent && row.index < index { index - 1 } else { index })
    }

    /// Where `block` would go if it were dropped next to `target`: the
    /// block its handle moves, the new parent and the index there, counted
    /// after the block left its place. `None` when it cannot go there or
    /// is there already. Next to a cell means next to its table, and next
    /// to the first line of a quote next to the quote.
    fn drop_place(
        &self,
        outline: &Outline,
        block: &BlockId,
        target: &BlockId,
        after: bool,
    ) -> Option<(BlockId, Option<BlockId>, u32)> {
        let row = self.movable_row(outline, block)?;
        let target = outline.handled(outline.row(target).ok()?);
        let index = self.place_in(outline, row, target.parent.as_ref(), target.index + u32::from(after))?;
        (row.parent != target.parent || row.index != index)
            .then(|| (row.id.clone(), target.parent.clone(), index))
    }

    /// The places at the gap in front of `target` or behind it where
    /// `block` can go: into each quote that starts below the gap, at its
    /// start, unless it is a callout; then deepest first into the block
    /// above the gap, behind it and behind each block it ends, up to the
    /// one next to `target`. A block above with children takes the drop as
    /// its first child instead. A view picks one by how far right the
    /// pointer is.
    pub fn drop_places(&self, block: &BlockId, target: &BlockId, after: bool) -> Vec<DropPlace> {
        let outline = Outline::of(&self.doc);
        let (Some(row), Ok(target)) = (self.movable_row(&outline, block), outline.row(target)) else {
            return Vec::new();
        };
        let target = outline.handled(target);
        let Ok(at) = outline.find(&target.id) else { return Vec::new() };
        // The blocks in reading order right above the gap and right below.
        let (above, below) = if after {
            let end = at
                + 1
                + outline.rows[at + 1..].iter().take_while(|row| outline.within(row, &target.id)).count();
            (Some(&outline.rows[end - 1]), outline.rows.get(end))
        } else {
            (at.checked_sub(1).map(|at| &outline.rows[at]), Some(target))
        };
        let mut places = Vec::new();
        // Into each quote that starts below the gap, innermost first. A
        // callout's first line stays first, so the block stops outside it.
        let mut quote = below;
        let mut starts = Vec::new();
        while let Some(row) = quote.filter(|row| row.is(kind::QUOTE) && !self.is_callout(&outline, row)) {
            starts.push((Some(row.id.clone()), 0));
            quote = row.children.first().and_then(|child| outline.row(child).ok());
        }
        places.extend(starts.into_iter().rev());
        match above {
            None => places.push((None, 0)),
            Some(above) if outline.outer(above).id == above.id && !above.children.is_empty() => {
                places.push((Some(above.id.clone()), 0));
            }
            Some(above) => {
                let mut row = outline.outer(above);
                if row.id == above.id {
                    places.push((Some(row.id.clone()), 0));
                }
                loop {
                    places.push((row.parent.clone(), row.index + 1));
                    match row.parent.as_ref().and_then(|parent| outline.row(parent).ok()) {
                        Some(parent) if row.index as usize + 1 == parent.children.len() => row = parent,
                        _ => break,
                    }
                }
            }
        }
        places
            .into_iter()
            .filter_map(|(parent, index)| {
                let to = self.place_in(&outline, row, parent.as_ref(), index)?;
                let moves = row.parent != parent || row.index != to;
                Some(DropPlace { parent, index, moves })
            })
            .collect()
    }

    /// Whether a quote is a callout: its first block is a paragraph that
    /// starts with `[!type]`. This holds with callouts drawn as quotes too,
    /// since the Markdown is the same.
    fn is_callout(&self, outline: &Outline, quote: &Row) -> bool {
        let Some(first) = quote.children.first().and_then(|child| outline.row(child).ok()) else {
            return false;
        };
        let Some(text) = first.is(kind::PARAGRAPH).then(|| self.doc.inline(&first.id)).flatten() else {
            return false;
        };
        let source = self.syntax.serialize_inline(&text);
        callout::header(&source, &folio_markdown::parse_inline(&source)).is_some()
    }

    /// Move a block, the one its handle moves, to one of its
    /// [`drop_places`](Self::drop_places). Returns whether it moved.
    pub fn move_block_into(&mut self, block: &BlockId, place: &DropPlace) -> Result<bool> {
        let outline = Outline::of(&self.doc);
        let Some(row) = self.movable_row(&outline, block) else { return Ok(false) };
        let Some(index) = self.place_in(&outline, row, place.parent.as_ref(), place.index) else {
            return Ok(false);
        };
        if row.parent == place.parent && row.index == index {
            return Ok(false);
        }
        let block = row.id.clone();
        self.move_row(&block, place.parent.clone(), index)
    }

    fn move_row(&mut self, block: &BlockId, parent: Option<BlockId>, index: u32) -> Result<bool> {
        self.change(false, |editor| {
            let selection = editor.selection();
            let parent = parent.as_ref().map_or(Parent::Root, Parent::Block);
            editor.doc.edit(Origin::Local, |edit| edit.move_block(block, parent, index))?;
            editor.keep_selection(selection)?;
            Ok(true)
        })
    }

    /// The block a handle on a block's line moves: the table for a cell,
    /// the quote or callout for its first line, the block itself
    /// otherwise.
    pub fn handled_block(&self, block: &BlockId) -> Option<BlockId> {
        let tree = self.doc.tree();
        Some(locate(&tree, block).ok()?.handled().node.id.clone())
    }

    /// Whether [`move_block_to`](Self::move_block_to) would move anything.
    pub fn can_move_block_to(&self, block: &BlockId, target: &BlockId, after: bool) -> bool {
        self.drop_place(&Outline::of(&self.doc), block, target, after).is_some()
    }

    /// Move a block with everything below it in front of another block or
    /// behind it, as a sibling of that block. Both stand for the block
    /// their handle moves, see [`handled_block`](Self::handled_block). This
    /// is what a drag on a block handle does. The selection stays in its text. Returns whether
    /// the block moved.
    pub fn move_block_to(&mut self, block: &BlockId, target: &BlockId, after: bool) -> Result<bool> {
        let Some((block, parent, index)) = self.drop_place(&Outline::of(&self.doc), block, target, after)
        else {
            return Ok(false);
        };
        self.move_row(&block, parent, index)
    }

    /// Put a paragraph holding a `/` behind the block a handle on `block`
    /// moves, with the caret behind the slash, so the slash menu opens
    /// there. This is what the add button next to a block handle does.
    pub fn add_below(&mut self, block: &BlockId) -> Result<()> {
        self.change(false, |editor| {
            let (parent, index) = {
                let tree = editor.doc.tree();
                let loc = locate(&tree, block)?.handled();
                (loc.parent_id(), loc.index)
            };
            let target = parent.as_ref().map_or(Parent::Root, Parent::Block);
            let new = editor.doc.edit(Origin::Local, |edit| {
                let paragraph = NewBlock::new(kind::PARAGRAPH).text(Inline::plain("/"));
                edit.insert_block(target, index + 1, paragraph)
            })?;
            editor.place_caret(&new, 1)
        })
    }

    /// Change the kind of the block that has the caret and set its
    /// attributes. Children the new kind cannot hold move out behind it.
    pub fn turn_into(&mut self, kind: &str, attrs: Attrs) -> Result<()> {
        self.change(false, |editor| {
            let (id, offset) = editor.caret()?;
            editor.turn_into_id(&id, kind, attrs)?;
            editor.place_caret(&id, offset)
        })
    }

    pub(crate) fn turn_into_id(&mut self, id: &BlockId, kind: &str, attrs: Attrs) -> Result<()> {
        let row = {
            let tree = self.doc.tree();
            locate(&tree, id)?.to_row()
        };
        self.turn_into_at(&row, kind, attrs)
    }

    pub(crate) fn turn_into_at(&mut self, row: &Row, kind: &str, attrs: Attrs) -> Result<()> {
        let schema = self.doc.schema().clone();
        let child_kinds: Vec<String> = row
            .children
            .iter()
            .map(|child| {
                self.doc
                    .kind(child)
                    .ok_or_else(|| EditorError::from(folio_model::ModelError::UnknownBlock(child.clone())))
            })
            .collect::<Result<_>>()?;
        self.doc.edit(Origin::Local, |edit| {
            edit.set_kind(&row.id, kind)?;
            for key in row.attrs.keys().filter(|key| !attrs.contains_key(*key)) {
                edit.set_attr(&row.id, key, None)?;
            }
            for (key, value) in &attrs {
                edit.set_attr(&row.id, key, Some(value.clone()))?;
            }
            let mut index = row.index + 1;
            for (child, child_kind) in row.children.iter().zip(&child_kinds) {
                if !schema.accepts(&schema.spec(kind).children, child_kind) {
                    edit.move_block(child, row.parent(), index)?;
                    index += 1;
                }
            }
            Ok::<_, EditorError>(())
        })?;
        self.place_caret(&row.id, 0)
    }

    /// Turn the mark on over the selection, or off when all of it has the
    /// mark already. Blanks at both ends of the selection stay as they
    /// are, so the result can be written with Markdown markers. Returns
    /// whether anything changed.
    pub fn toggle_mark(&mut self, name: &str) -> Result<bool> {
        if !self.has_range() {
            return self.toggle_markers(name);
        }
        let all_on = self.has_mark(name);
        self.set_mark(name, (!all_on).then_some(MarkValue::On))
    }

    /// Whether all of the selection has the mark, blanks at its ends
    /// aside. Without a selection nothing has.
    pub fn has_mark(&self, name: &str) -> bool {
        parts_have(&self.selected_parts().unwrap_or_default(), name)
    }

    /// Put a mark over the selection, or take it away with `None`. Blanks
    /// at both ends of the selection stay as they are. Returns whether
    /// there was anything to change.
    pub fn set_mark(&mut self, name: &str, value: Option<MarkValue>) -> Result<bool> {
        let parts = self.selected_parts()?;
        if parts.is_empty() {
            return Ok(false);
        }
        self.change(false, |editor| {
            editor.write_mark(&parts, name, value.as_ref())?;
            editor.refresh();
            Ok(true)
        })
    }

    pub(crate) fn write_mark(&mut self, parts: &[Part], name: &str, value: Option<&MarkValue>) -> Result<()> {
        self.doc.edit(Origin::Local, |edit| {
            for (id, content, range) in parts {
                let mut target = Inline::new();
                for (index, unit) in content.units().into_iter().enumerate() {
                    let mut marks = unit.marks.clone();
                    if range.contains(&index) {
                        match value {
                            Some(value) => marks.insert(name.to_owned(), value.clone()),
                            None => marks.remove(name),
                        };
                    }
                    target.push_unit(Unit { kind: unit.kind, marks: &marks });
                }
                edit.set_inline(id, &target)?;
            }
            Ok::<_, EditorError>(())
        })
    }

    /// The stretch of each block with marks that the selection covers, in
    /// units and without the blanks at its ends. Empty without a range.
    pub(crate) fn selected_parts(&self) -> Result<Vec<Part>> {
        if !self.has_range() {
            return Ok(Vec::new());
        }
        if self.far_anchor.is_none() {
            let Selection { anchor, head } = self.selection().ok_or(EditorError::NoFocus)?;
            if !self.is_rich(&head.block) {
                return Ok(Vec::new());
            }
            let (from, to) = (anchor.offset.min(head.offset), anchor.offset.max(head.offset));
            let content = self.doc.inline(&head.block).unwrap_or_default();
            return Ok(selected_part(head.block, content, from, to).into_iter().collect());
        }
        let outline = Outline::of(&self.doc);
        self.selected_parts_in(&outline)
    }

    /// Same as [`selected_parts`](Self::selected_parts), reusing an existing [`Outline`].
    pub(crate) fn selected_parts_in(&self, outline: &Outline) -> Result<Vec<Part>> {
        if !self.has_range() {
            return Ok(Vec::new());
        }
        let (start, end) = self.ordered_selection(outline)?;
        let (first, last) = (outline.find(&start.block)?, outline.find(&end.block)?);
        let mut parts: Vec<Part> = Vec::new();
        for (at, row) in outline.rows.iter().enumerate().take(last + 1).skip(first) {
            if text_kind(&self.doc, &row.kind) != TextKind::Rich {
                continue;
            }
            let content = self.doc.inline(&row.id).unwrap_or_default();
            let from = if at == first { start.offset } else { 0 };
            let to = if at == last { end.offset } else { u32::MAX };
            if let Some(part) = selected_part(row.id.clone(), content, from, to) {
                parts.push(part);
            }
        }
        Ok(parts)
    }

    /// At a caret, a mark is a pair of markers with the caret between them,
    /// and what is typed next has the mark. The same key again takes an
    /// empty pair away.
    fn toggle_markers(&mut self, name: &str) -> Result<bool> {
        let Some(Markers { marker, caret, empty_pair, inside, .. }) = self.markers(name)? else {
            return Ok(false);
        };
        // Inside text that has the mark already, more markers would only
        // break it up.
        if inside && !empty_pair {
            return Ok(false);
        }
        self.change(false, |editor| {
            let buffer = editor.buffer.as_mut().ok_or(EditorError::NoFocus)?;
            if empty_pair {
                buffer.replace(&mut editor.doc, caret - marker.len()..caret + marker.len(), "")?;
            } else {
                buffer.replace(&mut editor.doc, caret..caret, &format!("{marker}{marker}"))?;
                let inside = crate::BufferSelection::caret(caret + marker.len());
                buffer.set_selection(&editor.doc, inside)?;
            }
            Ok(true)
        })
    }

    /// The length of the opening markers when the caret stands in an empty
    /// pair of them, as in `*|*` or `***|***`.
    fn empty_pair_opening(&self) -> Result<Option<usize>> {
        for name in [folio_model::mark::EM, folio_model::mark::STRONG, folio_model::mark::STRIKE] {
            if let Some(Markers { empty_pair: true, pair, .. }) = self.markers(name)? {
                return Ok(Some(pair));
            }
        }
        Ok(None)
    }

    /// Whether the mark's key does something at the caret, and whether the
    /// caret is in text with the mark or between an empty pair of its
    /// markers.
    pub(crate) fn caret_mark(&self, name: &str) -> (bool, bool) {
        match self.markers(name) {
            Ok(Some(Markers { empty_pair, inside, .. })) => (empty_pair || !inside, empty_pair || inside),
            _ => (false, false),
        }
    }

    /// The markers of a mark around the caret. `None` for a mark without
    /// markers or a block that takes no marks.
    fn markers(&self, name: &str) -> Result<Option<Markers>> {
        let marker = match name {
            folio_model::mark::STRONG => "**",
            folio_model::mark::EM => "*",
            folio_model::mark::STRIKE => "~~",
            folio_model::mark::CODE => "`",
            _ => return Ok(None),
        };
        let buffer = self.buffer.as_ref().ok_or(EditorError::NoFocus)?;
        if !self.is_rich(buffer.block()) {
            return Ok(None);
        }
        let caret = buffer.selection().head;
        let text = buffer.text();
        // `**|**` is an empty pair of bold, not of italic, and `***|***` of
        // both. The shorter run says which, since the other may also open
        // or close a mark, as in `**bold***|*` and `*|***bold**`.
        let ch = marker.chars().next().unwrap_or_default();
        let before = text[..caret].chars().rev().take_while(|c| *c == ch).count();
        let after = text[caret..].chars().take_while(|c| *c == ch).count();
        let pair = before.min(after);
        let empty_pair = match name {
            folio_model::mark::EM => pair % 2 == 1,
            _ => pair >= marker.len(),
        };
        let units = buffer.parsed().content.units();
        let inside = buffer.parsed().map.sources().zip(&units).any(|(source, unit)| {
            source.start < caret && caret <= source.end && unit.marks.contains_key(name)
        }) && buffer.parsed().map.sources().zip(&units).any(|(source, unit)| {
            source.start >= caret && unit.marks.contains_key(name) && source.start - caret <= marker.len()
        });
        Ok(Some(Markers { marker, caret, empty_pair, inside, pair }))
    }

    pub(crate) fn is_rich(&self, id: &BlockId) -> bool {
        let kind = self.doc.kind(id).unwrap_or_default();
        text_kind(&self.doc, &kind) == TextKind::Rich
    }

    /// Tick or clear the box of a task item.
    pub fn toggle_task(&mut self, id: &BlockId) -> Result<()> {
        self.change(false, |editor| {
            let value = {
                let tree = editor.doc.tree();
                let node = tree
                    .find(id)
                    .ok_or_else(|| EditorError::from(folio_model::ModelError::UnknownBlock(id.clone())))?;
                let Some(AttrValue::Bool(checked)) = node.attrs.get(attr::CHECKED) else { return Ok(()) };
                Some(AttrValue::Bool(!checked))
            };
            editor.doc.edit(Origin::Local, |edit| edit.set_attr(id, attr::CHECKED, value))?;
            Ok(())
        })
    }

    /// Give a code block another info string, which starts with its
    /// language. An empty one takes it away. A fence cannot hold a backtick
    /// or a line break in its info string, so those are dropped.
    pub fn set_code_info(&mut self, id: &BlockId, info: &str) -> Result<()> {
        let info: String = info.chars().filter(|c| *c != '`' && *c != '\n' && *c != '\r').collect();
        let info = info.trim();
        self.change(false, |editor| {
            let value = {
                let tree = editor.doc.tree();
                let node = tree
                    .find(id)
                    .ok_or_else(|| EditorError::from(folio_model::ModelError::UnknownBlock(id.clone())))?;
                if node.kind != kind::CODE_BLOCK {
                    return Ok(());
                }
                let value = (!info.is_empty()).then(|| AttrValue::Str(info.to_owned()));
                if node.attrs.get(attr::INFO) == value.as_ref() {
                    return Ok(());
                }
                value
            };
            editor.doc.edit(Origin::Local, |edit| edit.set_attr(id, attr::INFO, value))?;
            // The opening fence in the buffer names the language too.
            editor.refresh();
            Ok(())
        })
    }

    /// The selection as Markdown, for the clipboard. Within one block it
    /// is the text of the buffer. Across blocks it is the blocks, each cut
    /// to what is selected.
    pub fn selected_markdown(&self) -> String {
        let Some(buffer) = self.buffer.as_ref().filter(|_| self.has_range()) else { return String::new() };
        if self.far_anchor.is_none() {
            return buffer.text()[buffer.selection().range()].to_owned();
        }
        let outline = Outline::of(&self.doc);
        let Ok((start, end)) = self.ordered_selection(&outline) else { return String::new() };
        let (Ok(first), Ok(last)) = (outline.find(&start.block), outline.find(&end.block)) else {
            return String::new();
        };
        // A table the selection covers goes whole, with its rows and cells.
        let Ok(tables) = self.reached_tables(&outline, &start, &end) else { return String::new() };
        let tables: Vec<(usize, usize)> =
            tables.into_iter().filter(|(_, _, whole)| *whole).map(|(at, span, _)| (at, span)).collect();
        let first = tables.iter().fold(first, |first, (at, _)| first.min(*at));
        let tree = self.doc.tree();
        let blocks: Vec<folio_model::Block> = (first..=last)
            .filter_map(|at| {
                let row = &outline.rows[at];
                if let Some((table, _)) = tables.iter().find(|(table, span)| (*table..=*span).contains(&at)) {
                    return (*table == at)
                        .then(|| tree.find(&row.id).map(folio_model::Block::from))
                        .flatten();
                }
                let from = if row.id == start.block { start.offset } else { 0 };
                let to = if row.id == end.block { end.offset } else { u32::MAX };
                Some(folio_model::Block {
                    kind: row.kind.clone(),
                    attrs: row.attrs.clone(),
                    text: self.doc.inline(&row.id).unwrap_or_default().slice(from..to),
                    children: Vec::new(),
                })
            })
            .collect();
        self.syntax.export(&blocks).trim_end().to_owned()
    }

    /// Put Markdown from the clipboard at the caret. One paragraph goes
    /// into the block as text. Anything more splits the block and goes
    /// between the halves as blocks.
    pub fn paste(&mut self, markdown: &str) -> Result<()> {
        if self.buffer.as_ref().is_some_and(BlockBuffer::is_empty_container) && !self.has_range() {
            return self.one_step(|editor| {
                editor.change(false, |editor| {
                    editor.buffer.as_mut().ok_or(EditorError::NoFocus)?.fill(&mut editor.doc)
                })?;
                editor.paste(markdown)
            });
        }
        if self.in_textless_block() {
            return self.one_step(|editor| {
                editor.exit_block()?;
                editor.paste(markdown)
            });
        }
        // Plain text, such as code, takes the paste over its selection in
        // one edit, so a fence that is pasted over stays whole.
        let plain = self.far_anchor.is_none() && self.caret().is_ok_and(|(id, _)| !self.is_rich(&id));
        if self.has_range() && !plain {
            self.delete_selection()?;
        }
        let (id, offset) = self.caret()?;
        let blocks = self.syntax.import(markdown);
        let one_paragraph = matches!(blocks.as_slice(), [block] if block.kind == kind::PARAGRAPH);
        if self.doc.kind(&id).as_deref() == Some(kind::TABLE_CELL) {
            // A cell holds one line of text and no blocks.
            let line = markdown.split_whitespace().collect::<Vec<_>>().join(" ");
            return self.change(false, |editor| {
                let buffer = editor.buffer.as_mut().ok_or(EditorError::NoFocus)?;
                let range = buffer.selection().range();
                buffer.replace(&mut editor.doc, range, &line)
            });
        }
        if blocks.is_empty() || one_paragraph || !self.is_rich(&id) {
            let text = if self.is_rich(&id) { markdown.trim_end_matches('\n') } else { markdown };
            return self.change(false, |editor| {
                let buffer = editor.buffer.as_mut().ok_or(EditorError::NoFocus)?;
                let range = buffer.selection().range();
                buffer.replace(&mut editor.doc, range, text)
            });
        }
        self.change(false, |editor| {
            let (row, content) = {
                let tree = editor.doc.tree();
                let loc = locate(&tree, &id)?;
                (loc.to_row(), loc.node.text.clone())
            };
            let (mut head, tail) = (content.slice(0..offset), content.slice(offset..u32::MAX));
            let mut blocks = blocks;
            let joins =
                |block: &folio_model::Block| editor.doc.schema().spec(&block.kind).text == TextKind::Rich;
            // The first pasted block continues the text in front of the
            // caret, and the text behind the caret continues the last one.
            // So cutting text and pasting it back changes nothing.
            if !head.is_empty() && joins(&blocks[0]) && blocks[0].children.is_empty() {
                head.append(&blocks.remove(0).text);
            }
            if blocks.is_empty() {
                let seam = head.len();
                head.append(&tail);
                editor.doc.edit(Origin::Local, |edit| edit.set_inline(&id, &head))?;
                return editor.place_caret(&id, seam);
            }
            let seam = blocks
                .last()
                .filter(|last| joins(last) && last.children.is_empty())
                .map(|last| last.text.len());
            if let (Some(_), Some(last)) = (seam, blocks.last_mut()) {
                last.text.append(&tail);
            }
            let keep = !head.is_empty() || !row.children.is_empty();
            let (caret, at) = editor.doc.edit(Origin::Local, |edit| {
                let inserted = edit.insert_trees(row.parent(), row.index + 1, &blocks)?;
                let last = inserted.last().cloned();
                let index = row.index + 1 + inserted.len() as u32;
                let tail_block = match seam {
                    Some(_) => None,
                    None if tail.is_empty() => None,
                    None => Some(edit.insert_block(row.parent(), index, successor(&row, tail.clone()))?),
                };
                if keep {
                    edit.set_inline(&id, &head)?;
                } else {
                    // Nothing stands in front of the caret, so the pasted
                    // blocks take the place of this one.
                    edit.remove_block(&id)?;
                }
                Ok::<_, EditorError>(match (seam, last, tail_block) {
                    (Some(seam), Some(last), _) => (last, seam),
                    (None, _, Some(tail)) => (tail, 0),
                    (None, Some(last), None) => (last, u32::MAX),
                    (_, None, _) => (id.clone(), head.len()),
                })
            })?;
            // A pasted quote or list has its text in its last child.
            let caret = last_text(&editor.doc, &caret);
            editor.place_caret(&caret, at)
        })
    }

    /// Move the head of the selection to the next word boundary.
    pub fn move_word(&mut self, forward: bool, extend: bool) -> Result<()> {
        let buffer = self.buffer.as_ref().ok_or(EditorError::NoFocus)?;
        let own = buffer.selection();
        let Some(head) = word_boundary(buffer.text(), own.head, forward) else {
            return self.move_caret(forward, extend);
        };
        if !extend {
            self.far_anchor = None;
        }
        let anchor = if extend { own.anchor } else { head };
        self.end_typing();
        let buffer = self.buffer.as_mut().ok_or(EditorError::NoFocus)?;
        buffer.set_selection(&self.doc, crate::BufferSelection { anchor, head })
    }

    /// Delete from the caret to the next word boundary, or the selection.
    pub fn delete_word(&mut self, forward: bool) -> Result<()> {
        if self.has_range() {
            return self.delete_selection();
        }
        let buffer = self.buffer.as_ref().ok_or(EditorError::NoFocus)?;
        let caret = buffer.selection().head;
        let Some(to) = word_boundary(buffer.text(), caret, forward) else {
            return if forward { self.delete() } else { self.backspace() };
        };
        self.change(false, |editor| {
            let buffer = editor.buffer.as_mut().ok_or(EditorError::NoFocus)?;
            buffer.replace(&mut editor.doc, caret.min(to)..caret.max(to), "")
        })
    }

    /// Select the word the caret is in or next to.
    pub fn select_word(&mut self) -> Result<()> {
        let buffer = self.buffer.as_ref().ok_or(EditorError::NoFocus)?;
        let (text, caret) = (buffer.text(), buffer.selection().head);
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let start = text[..caret]
            .char_indices()
            .rev()
            .take_while(|(_, c)| is_word(*c))
            .last()
            .map_or(caret, |(at, _)| at);
        let end = caret + text[caret..].find(|c: char| !is_word(c)).unwrap_or(text.len() - caret);
        self.set_selection(crate::BufferSelection { anchor: start, head: end })
    }

    /// Select the whole block the caret is in.
    pub fn select_block(&mut self) -> Result<()> {
        let len = self.buffer.as_ref().ok_or(EditorError::NoFocus)?.text().len();
        self.set_selection(crate::BufferSelection { anchor: 0, head: len })
    }

    /// Markdown typed at the start of a block changes the block: `- `
    /// makes a list item, `1. ` a numbered item, `> ` a quote and `[ ] ` a
    /// task. The typed characters stay their own undo group, so one undo
    /// brings them back as text. The buffer takes care of `# `.
    fn input_rule(&mut self) -> Result<()> {
        let buffer = self.buffer.as_ref().ok_or(EditorError::NoFocus)?;
        let caret = buffer.selection().head;
        let (prefix, rest) = buffer.text().split_at(caret);
        let id = buffer.block().clone();
        let block_kind = self.doc.kind(&id).unwrap_or_default();

        let mut attrs = Attrs::new();
        let digits = prefix.bytes().take_while(u8::is_ascii_digit).count();
        let target = match (block_kind.as_str(), prefix) {
            (kind::PARAGRAPH, "- " | "* " | "+ ") => kind::LIST_ITEM,
            (kind::PARAGRAPH, "> ") => kind::QUOTE,
            (kind::PARAGRAPH, _) if (1..=9).contains(&digits) && matches!(&prefix[digits..], ". " | ") ") => {
                attrs.insert(attr::ORDERED.to_owned(), AttrValue::Bool(true));
                let number: i64 = prefix[..digits].parse().unwrap_or(1);
                if number != 1 {
                    attrs.insert(attr::START.to_owned(), AttrValue::Int(number));
                }
                kind::LIST_ITEM
            }
            (kind::LIST_ITEM, "[ ] " | "[x] " | "[X] ") => {
                attrs.insert(attr::CHECKED.to_owned(), AttrValue::Bool(prefix != "[ ] "));
                kind::LIST_ITEM
            }
            _ => return Ok(()),
        };
        let rest = self.syntax.parse_inline(rest).content;
        self.change(false, |editor| {
            let row = {
                let tree = editor.doc.tree();
                locate(&tree, &id)?.to_row()
            };
            editor.doc.edit(Origin::Local, |edit| edit.set_inline(&id, &rest))?;
            if target == kind::QUOTE {
                editor.doc.edit(Origin::Local, |edit| {
                    let quote = edit.insert_block(row.parent(), row.index, NewBlock::new(kind::QUOTE))?;
                    edit.move_block(&id, Parent::Block(&quote), 0)
                })?;
                return editor.place_caret(&id, 0);
            }
            // A task keeps what the item already says about its list.
            let mut attrs = attrs.clone();
            if row.is(kind::LIST_ITEM) {
                attrs.extend(row.attrs.clone());
            }
            editor.turn_into_at(&row, target, attrs)
        })
    }
}

fn selected_part(id: BlockId, content: Inline, from: u32, to: u32) -> Option<Part> {
    let units = content.units();
    let mut offset = 0;
    let mut first = None;
    let mut last = None;
    for (index, unit) in units.iter().enumerate() {
        if offset >= from && offset < to {
            let is_blank = matches!(unit.kind, folio_model::UnitKind::Char(c) if c.is_whitespace());
            if !is_blank {
                first.get_or_insert(index);
                last = Some(index);
            }
        }
        offset += unit.kind.len();
    }
    drop(units);
    let (first, last) = (first?, last?);
    Some((id, content, first..last + 1))
}

/// Remove a block. Its children take its place.
fn remove_keeping_children(edit: &mut folio_model::Edit<'_>, row: &Row) -> Result<()> {
    for (offset, child) in row.children.iter().enumerate() {
        // A child may already be gone with a block removed before.
        match edit.move_block(child, row.parent(), row.index + 1 + offset as u32) {
            Ok(()) | Err(folio_model::ModelError::UnknownBlock(_)) => {}
            Err(error) => return Err(error.into()),
        }
    }
    match edit.remove_block(&row.id) {
        Ok(()) | Err(folio_model::ModelError::UnknownBlock(_)) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// The next word boundary from `from` in a direction, or `None` at the edge
/// of the text.
fn word_boundary(text: &str, from: usize, forward: bool) -> Option<usize> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    if forward {
        let rest = &text[from..];
        if rest.is_empty() {
            return None;
        }
        let Some(gap) = rest.find(is_word) else { return Some(text.len()) };
        let word = rest[gap..].find(|c: char| !is_word(c)).unwrap_or(rest.len() - gap);
        Some(from + gap + word)
    } else {
        let rest = &text[..from];
        if rest.is_empty() {
            return None;
        }
        let Some(end) = rest.rfind(is_word) else { return Some(0) };
        let start = rest[..end]
            .rfind(|c: char| !is_word(c))
            .map_or(0, |at| at + rest[at..].chars().next().map_or(1, char::len_utf8));
        Some(start)
    }
}

/// The bracket that closes `opener`.
fn closer_of(opener: &str) -> Option<&'static str> {
    match opener {
        "(" => Some(")"),
        "[" => Some("]"),
        "{" => Some("}"),
        _ => None,
    }
}

/// The text of a block that has any, for a change that takes part of it.
fn edit_text(doc: &Doc, row: &Row) -> Option<Inline> {
    (text_kind(doc, &row.kind) != TextKind::None).then(|| doc.inline(&row.id)).flatten()
}
