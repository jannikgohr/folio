//! The editing session: the one place that changes a document.

use std::ops::Range;

use folio_model::{Doc, Edit, Origin, Position};

use crate::buffer::{BlockBuffer, BufferSelection, EditorError, Refresh};

/// A document and the buffer of the block that has the caret.
///
/// The editor owns the document, and a document only changes through
/// `&mut`. So every change, whether typed, made by a command or received
/// from another replica, passes through here, and the editor brings the
/// buffer up to date before it returns. No caller can leave the two out of
/// step.
pub struct Editor {
    doc: Doc,
    buffer: Option<BlockBuffer>,
}

impl Editor {
    pub fn new(doc: Doc) -> Self {
        Editor { doc, buffer: None }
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

    /// Put the caret at `caret` and open the buffer of its block.
    pub fn focus(&mut self, caret: &Position) -> Result<(), EditorError> {
        self.buffer = Some(BlockBuffer::open(&self.doc, caret)?);
        Ok(())
    }

    /// Take the caret out of the document.
    pub fn blur(&mut self) {
        self.buffer = None;
    }

    pub fn set_selection(&mut self, selection: BufferSelection) -> Result<(), EditorError> {
        let buffer = self.buffer.as_mut().ok_or(EditorError::NoFocus)?;
        buffer.set_selection(&self.doc, selection)
    }

    /// Replace a range of the buffer and leave the caret behind the
    /// inserted text.
    pub fn replace(&mut self, range: Range<usize>, insert: &str) -> Result<(), EditorError> {
        let buffer = self.buffer.as_mut().ok_or(EditorError::NoFocus)?;
        buffer.replace(&mut self.doc, range, insert)
    }

    /// Type text over the selection.
    pub fn insert(&mut self, text: &str) -> Result<(), EditorError> {
        let buffer = self.buffer.as_mut().ok_or(EditorError::NoFocus)?;
        let range = buffer.selection().range();
        buffer.replace(&mut self.doc, range, text)
    }

    /// Delete the selection, or the character before the caret.
    pub fn backspace(&mut self) -> Result<(), EditorError> {
        let buffer = self.buffer.as_mut().ok_or(EditorError::NoFocus)?;
        buffer.backspace(&mut self.doc)
    }

    /// Change the document in one transaction. The buffer has caught up
    /// when this returns.
    pub fn edit<R>(&mut self, origin: Origin, f: impl FnOnce(&mut Edit<'_>) -> R) -> R {
        let result = self.doc.edit(origin, f);
        self.refresh();
        result
    }

    /// Apply an update from another replica and say what it did to the
    /// buffer.
    pub fn apply_update(&mut self, update: &[u8]) -> Result<Refresh, EditorError> {
        self.doc.apply_update(update)?;
        Ok(self.refresh())
    }

    fn refresh(&mut self) -> Refresh {
        let refresh = self.buffer.as_mut().map_or(Refresh::Unchanged, |buffer| buffer.refresh(&self.doc));
        if refresh == Refresh::Gone {
            self.buffer = None;
        }
        refresh
    }
}
