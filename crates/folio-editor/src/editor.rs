//! The editing session: the one place that changes a document.

use std::ops::Range;
use std::sync::Arc;

use folio_markdown::Syntax;
use folio_model::{
    Affinity, Doc, Edit, NewBlock, Node, Origin, Parent, Position, Schema, StickyPosition, TextKind, Tree,
};

use crate::buffer::{BlockBuffer, BufferSelection, EditorError, Refresh};

/// A selection in the document. `anchor` stays put while `head` moves, and
/// the two may be in different blocks. Both are equal for a caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Position,
    pub head: Position,
}

impl Selection {
    pub fn caret(position: Position) -> Self {
        Selection { anchor: position.clone(), head: position }
    }

    pub fn is_caret(&self) -> bool {
        self.anchor.block == self.head.block && self.anchor.offset == self.head.offset
    }
}

/// The selection before and after one undo group.
#[derive(Clone, Debug)]
struct Step {
    before: Option<Selection>,
    after: Option<Selection>,
}

/// A document and the buffer of the block that has the caret.
///
/// The editor owns the document, and a document only changes through
/// `&mut`. So every change, whether typed, made by a command or received
/// from another replica, passes through here, and the editor brings the
/// buffer up to date before it returns. No caller can leave the two out of
/// step.
pub struct Editor {
    pub(crate) doc: Doc,
    /// The inline syntax of the buffer, the clipboard and files.
    pub(crate) syntax: Syntax,
    /// The buffer of the block that holds the head of the selection.
    pub(crate) buffer: Option<BlockBuffer>,
    /// The anchor of the selection when it is in another block than the
    /// head. Otherwise the buffer holds both ends.
    pub(crate) far_anchor: Option<StickyPosition>,
    /// One step per undo group of the document, in the same order.
    undone: Vec<Step>,
    redone: Vec<Step>,
    /// The last change was typing, so more typing joins its undo group.
    typing: bool,
    /// Inside [`Editor::one_step`], where the undo group stays open.
    in_step: bool,
    /// Whether an opening bracket brings its closing one, see
    /// [`Editor::set_auto_pair`].
    pub(crate) auto_pair: bool,
    /// Whether a quote that starts with `[!type]` is a callout, see
    /// [`Editor::set_callouts`].
    pub(crate) callouts: bool,
    /// What the host's checkers found, attached to the content.
    pub(crate) diagnostics: Vec<crate::diagnostics::Stuck>,
    /// The completion trigger the user closed the menu on.
    pub(crate) dismissed: std::cell::RefCell<crate::complete::Dismissed>,
}

impl Editor {
    /// An editor with the standard inline syntax.
    pub fn new(doc: Doc) -> Self {
        Editor::with_syntax(doc, Syntax::standard())
    }

    /// An editor whose text is read and written with `syntax`. The host
    /// uses the same syntax for the files of the document.
    pub fn with_syntax(doc: Doc, syntax: Syntax) -> Self {
        Editor {
            doc,
            syntax,
            buffer: None,
            far_anchor: None,
            undone: Vec::new(),
            redone: Vec::new(),
            typing: false,
            in_step: false,
            auto_pair: true,
            callouts: true,
            dismissed: std::cell::RefCell::new(None),
            diagnostics: Vec::new(),
        }
    }

    /// An editor on a Markdown file, read with `syntax`, with the caret at
    /// the start of the first block that has text, or of the first leaf,
    /// such as a divider, when none has text. An empty file is one empty
    /// paragraph.
    pub fn open(markdown: &str, syntax: Syntax) -> Self {
        let mut doc = Doc::new(Arc::new(Schema::core()));
        let blocks = import(markdown, &syntax);
        doc.edit(Origin::System, |edit| edit.insert_trees(Parent::Root, 0, &blocks))
            .expect("an imported file is a valid document");
        let mut editor = Editor::with_syntax(doc, syntax);
        editor.keep_caret(None);
        editor
    }

    pub fn syntax(&self) -> &Syntax {
        &self.syntax
    }

    /// Turn the pairing of brackets on or off. It is on at the start: `(`,
    /// `[` and `{` bring their closing bracket or wrap the selection, a
    /// closing bracket typed in front of the same one steps over it, and
    /// Backspace inside an empty pair takes both. Code is left alone.
    pub fn set_auto_pair(&mut self, on: bool) {
        self.auto_pair = on;
    }

    /// Turn callouts on or off. They are on at the start. Off, a quote
    /// that starts with `[!type]` is drawn and typed in as any other
    /// quote. The document holds the same either way.
    pub fn set_callouts(&mut self, on: bool) {
        self.callouts = on;
    }

    pub fn callouts(&self) -> bool {
        self.callouts
    }

    pub fn doc(&self) -> &Doc {
        &self.doc
    }

    pub fn into_doc(self) -> Doc {
        self.doc
    }

    /// The buffer of the block that has the caret.
    pub fn buffer(&self) -> Option<&BlockBuffer> {
        self.buffer.as_ref()
    }

    /// The selection, or `None` when no block has the caret.
    pub fn selection(&self) -> Option<Selection> {
        let buffer = self.buffer.as_ref()?;
        let selection = buffer.selection();
        let head = buffer.position(selection.head);
        let far = self.far_anchor.as_ref().and_then(|anchor| self.doc.resolve(anchor));
        let anchor = far.unwrap_or_else(|| buffer.position(selection.anchor));
        Some(Selection { anchor, head })
    }

    /// Put the caret at `caret` and open the buffer of its block.
    pub fn focus(&mut self, caret: &Position) -> Result<(), EditorError> {
        self.select(&Selection::caret(caret.clone()))
    }

    /// Select from `anchor` to `head`. The buffer opens on the head's
    /// block.
    pub fn select(&mut self, selection: &Selection) -> Result<(), EditorError> {
        self.end_typing();
        self.place(selection)
    }

    /// In a document without blocks, write the empty paragraph a view shows
    /// there and put the caret in it. A merge can leave no block, and the
    /// update that brings one back may still be on its way, so the
    /// paragraph is written only when someone types into it.
    pub fn open_empty(&mut self) -> Result<(), EditorError> {
        if !self.doc.tree().blocks.is_empty() {
            return Ok(());
        }
        let block = self.doc.edit(Origin::System, |edit| {
            edit.insert_block(Parent::Root, 0, NewBlock::new(folio_model::kind::PARAGRAPH))
        })?;
        self.place_caret(&block, 0)
    }

    /// Take the caret out of the document.
    pub fn blur(&mut self) {
        self.end_typing();
        self.buffer = None;
        self.far_anchor = None;
    }

    /// Select within the block that has the caret, in buffer offsets.
    pub fn set_selection(&mut self, selection: BufferSelection) -> Result<(), EditorError> {
        self.end_typing();
        let buffer = self.buffer.as_mut().ok_or(EditorError::NoFocus)?;
        buffer.set_selection(&self.doc, selection)?;
        self.far_anchor = None;
        Ok(())
    }

    /// Replace a range of the buffer and leave the caret behind the
    /// inserted text.
    pub fn replace(&mut self, range: Range<usize>, insert: &str) -> Result<(), EditorError> {
        self.change(false, |editor| {
            editor.far_anchor = None;
            let buffer = editor.buffer.as_mut().ok_or(EditorError::NoFocus)?;
            buffer.replace(&mut editor.doc, range, insert)
        })
    }

    /// Change the document in one transaction. The buffer has caught up
    /// when this returns.
    pub fn edit<R>(&mut self, origin: Origin, f: impl FnOnce(&mut Edit<'_>) -> R) -> R {
        self.end_typing();
        let before = self.selection();
        let version = self.doc.version();
        let result = self.doc.edit(origin, f);
        self.refresh();
        if self.doc.version() != version {
            self.record(before);
        }
        self.close_undo_group();
        result
    }

    /// Run several commands as one step for undo, such as the delete and
    /// the paste that move a picture.
    pub fn one_step<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        self.end_typing();
        let outer = std::mem::replace(&mut self.in_step, true);
        let result = f(self);
        self.in_step = outer;
        self.close_undo_group();
        result
    }

    fn close_undo_group(&mut self) {
        if !self.in_step {
            self.doc.close_undo_group();
        }
    }

    /// Apply an update from another replica and say what it did to the
    /// buffer. When the buffer's block is gone, or no block had the caret
    /// yet, the caret goes to the start of a block.
    pub fn apply_update(&mut self, update: &[u8]) -> Result<Refresh, EditorError> {
        let before = self.doc.tree();
        let open = self.buffer.as_ref().map(|buffer| buffer.block().clone());
        self.doc.apply_update(update)?;
        let refresh = self.refresh().max_gone(self.drop_unlisted());
        if self.buffer.is_none() {
            // The caret goes to the block now in the place of its own.
            let near = open.and_then(|open| places(&self.doc, &before).position(|node| node.id == open));
            self.keep_caret(near);
        }
        Ok(refresh)
    }

    /// End the current undo group. Typing joins one group until something
    /// else happens or a word ends. A host that wants groups by time calls
    /// this from a timer.
    pub fn break_undo_group(&mut self) {
        self.end_typing();
    }

    /// Take back the last group of local changes and put the selection
    /// where it was before them. Returns whether there was one.
    pub fn undo(&mut self) -> bool {
        self.take_back(true)
    }

    pub fn redo(&mut self) -> bool {
        self.take_back(false)
    }

    /// Undo or redo one group that changes the document. Yrs passes over
    /// groups whose items cancel out, and this goes on over groups that
    /// only swap text for the same text, so neither counts as a step. The
    /// steps of the selection follow the groups Yrs moved.
    fn take_back(&mut self, undo: bool) -> bool {
        self.end_typing();
        let tree = self.doc.tree();
        loop {
            let done = if undo { self.doc.undo() } else { self.doc.redo() };
            let (undone, redone) = self.doc.undo_depth();
            let ((from, from_depth), (to, to_depth)) = match undo {
                true => ((&mut self.undone, undone), (&mut self.redone, redone)),
                false => ((&mut self.redone, redone), (&mut self.undone, undone)),
            };
            let step = pop_to(from, from_depth);
            if !done {
                self.refresh();
                return false;
            }
            let selection = if undo { step.before.clone() } else { step.after.clone() };
            push_to(to, to_depth, step);
            if *self.doc.tree() != *tree {
                self.restore(selection.as_ref());
                return true;
            }
        }
    }

    /// Run one local change. Typing that follows typing joins its undo
    /// group, anything else is a group of its own.
    pub(crate) fn change<R>(
        &mut self,
        typing: bool,
        f: impl FnOnce(&mut Self) -> Result<R, EditorError>,
    ) -> Result<R, EditorError> {
        if !(typing && self.typing) {
            self.close_undo_group();
        }
        let before = self.selection();
        let version = self.doc.version();
        let result = f(self);
        // A command that changed nothing is no step and extends none.
        if self.doc.version() != version {
            self.record(before);
        }
        self.typing = typing;
        if !typing {
            self.close_undo_group();
        }
        result
    }

    pub(crate) fn end_typing(&mut self) {
        self.typing = false;
        self.close_undo_group();
    }

    /// Note the selection around the undo group the document just opened
    /// or extended.
    fn record(&mut self, before: Option<Selection>) {
        let (undo, redo) = self.doc.undo_depth();
        // A new local change empties the redo stack.
        self.redone.truncate(redo);
        let after = self.selection();
        if undo > self.undone.len() {
            self.undone.resize(undo - 1, Step { before: None, after: None });
            self.undone.push(Step { before, after });
        } else {
            self.undone.truncate(undo);
            if let Some(step) = self.undone.last_mut() {
                step.after = after;
            }
        }
    }

    /// Put the selection somewhere without ending an undo group.
    pub(crate) fn place(&mut self, selection: &Selection) -> Result<(), EditorError> {
        let mut buffer = BlockBuffer::open(&self.doc, &selection.head, &self.syntax)?;
        self.far_anchor = None;
        if selection.anchor.block == selection.head.block {
            let anchor = buffer.parsed().map.to_buffer(selection.anchor.offset, selection.anchor.affinity);
            let head = buffer.selection().head;
            buffer.set_selection(&self.doc, BufferSelection { anchor, head })?;
        } else {
            self.far_anchor = Some(self.doc.stick(&selection.anchor)?);
        }
        self.buffer = Some(buffer);
        Ok(())
    }

    pub(crate) fn place_caret(
        &mut self,
        block: &folio_model::BlockId,
        offset: u32,
    ) -> Result<(), EditorError> {
        self.place(&Selection::caret(Position::new(block.clone(), offset, Affinity::After)))
    }

    /// After undo or redo: reopen the buffer, since its block may have
    /// changed kind or gone, and put the selection back.
    fn restore(&mut self, selection: Option<&Selection>) {
        let fallback = self.selection();
        self.buffer = None;
        self.far_anchor = None;
        for selection in selection.into_iter().chain(&fallback) {
            if self.place(selection).is_ok() && !self.drop_unlisted() {
                return;
            }
        }
    }

    /// A merge can leave a block in the document that no parent lists, for
    /// one when it was moved into a block someone else deleted. Such a
    /// block is not part of the tree, so the caret cannot stay in it.
    /// Returns whether the buffer was closed.
    pub(crate) fn drop_unlisted(&mut self) -> bool {
        let Some(selection) = self.selection() else { return false };
        let tree = self.doc.tree();
        if tree.find(&selection.head.block).is_none() {
            self.buffer = None;
            self.far_anchor = None;
            return true;
        }
        if tree.find(&selection.anchor.block).is_none() {
            self.far_anchor = None;
        }
        false
    }

    /// With no block holding the caret, put it at the start of the block
    /// at index `near` among the blocks that can hold it, or of the last
    /// one when there are fewer. Without `near`, at the start of the first
    /// block with text, or of the first leaf when none has text.
    pub(crate) fn keep_caret(&mut self, near: Option<usize>) {
        if self.buffer.is_some() {
            return;
        }
        let tree = self.doc.tree();
        let places: Vec<&Node> = places(&self.doc, &tree).collect();
        let place = match near {
            Some(near) => places.get(near.min(places.len().saturating_sub(1))),
            None => places.iter().find(|node| self.doc.schema().spec(&node.kind).text != TextKind::None),
        };
        if let Some(block) = place.or(places.first()).map(|node| node.id.clone()) {
            let _ = self.place_caret(&block, 0);
        }
    }

    pub(crate) fn refresh(&mut self) -> Refresh {
        let refresh = self.buffer.as_mut().map_or(Refresh::Unchanged, |buffer| buffer.refresh(&self.doc));
        if refresh == Refresh::Gone {
            self.buffer = None;
            self.far_anchor = None;
        }
        refresh
    }
}

/// Take the steps above `depth` off a stack of steps and return the one
/// Yrs took back. Yrs passes over groups that change nothing on the way,
/// and those go with it.
fn pop_to(steps: &mut Vec<Step>, depth: usize) -> Step {
    let popped = steps.split_off(depth.min(steps.len()));
    popped.into_iter().next().unwrap_or(Step { before: None, after: None })
}

/// Put a step on a stack of steps that Yrs has `depth` groups on.
fn push_to(steps: &mut Vec<Step>, depth: usize, step: Step) {
    steps.resize(depth.saturating_sub(1), Step { before: None, after: None });
    steps.push(step);
}

/// The blocks that can hold the caret, in document order: those with text
/// and the leaves, such as a divider.
fn places<'a>(doc: &Doc, tree: &'a Tree) -> impl Iterator<Item = &'a Node> {
    let schema = doc.schema().clone();
    tree.iter().filter(move |node| schema.spec(&node.kind).text != TextKind::None || node.children.is_empty())
}

/// The blocks of a Markdown file. An empty file is one empty paragraph.
fn import(markdown: &str, syntax: &Syntax) -> Vec<folio_model::Block> {
    let blocks = syntax.import(markdown);
    if blocks.is_empty() { syntax.import("<br>") } else { blocks }
}

/// The syntax of a note in the editor of `folio-web`: the standard one,
/// without [`folio_markdown::Mentions`] when `mentions` is off. A host
/// that reads or writes the same notes elsewhere uses this too, since a
/// `@name` is a mention under one and text under the other.
pub fn note_syntax(mentions: bool) -> Syntax {
    if mentions {
        return Syntax::standard();
    }
    Syntax::core().with(folio_markdown::Wikilinks).with(folio_markdown::Math)
}

/// The document [`Editor::open`] makes of a Markdown file, as one v1
/// update that is the same bytes on every machine. Replicas that seed the
/// same file apart and merge hold one copy of it.
///
/// Seeds of one file share a Yrs client id, taken from a hash of the
/// file, and their block ids come from that hash and each block's place in
/// pre-order. Seeds of different files get different ids and merge as two
/// copies. Live edits never write under a seed's client id: a host opens
/// an empty replica, which has a random one, and applies the seed to it.
pub fn seed_update(markdown: &str, syntax: &Syntax) -> Vec<u8> {
    let body = fnv1a(FNV_OFFSET, markdown.as_bytes());
    // Yjs in JavaScript needs a safe integer.
    let client_id = (body as u64 & ((1 << 53) - 1)).max(1);
    let mut index = 0u64;
    let ids = move || {
        let id = fnv1a(body, &index.to_le_bytes());
        index += 1;
        folio_model::BlockId::new(format!("{id:032x}"))
    };
    Doc::seed(Arc::new(Schema::core()), client_id, &import(markdown, syntax), ids)
        .expect("an imported file is a valid document")
}

const FNV_OFFSET: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;

/// 128-bit FNV-1a: the same on every platform and Rust version, unlike
/// the hasher of the standard library.
fn fnv1a(mut hash: u128, bytes: &[u8]) -> u128 {
    for &byte in bytes {
        hash ^= u128::from(byte);
        hash = hash.wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
    }
    hash
}
