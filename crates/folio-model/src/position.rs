//! Positions inside block text.

use crate::tree::BlockId;

/// Which neighbor a position belongs to. Marker text can sit between two
/// characters of content, and an insertion by someone else can land exactly
/// at the position. The affinity decides both cases.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Affinity {
    /// The position follows the character or atom before it.
    Before,
    /// The position precedes the character or atom after it.
    After,
}

/// A point in a block's text. The offset counts UTF-8 bytes of text and one
/// per atom.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Position {
    pub block: BlockId,
    pub offset: u32,
    pub affinity: Affinity,
}

impl Position {
    pub fn new(block: BlockId, offset: u32, affinity: Affinity) -> Self {
        Position { block, offset, affinity }
    }
}

/// A position that follows the content it is attached to through later
/// edits, local or remote. Resolve it with [`crate::Doc::resolve`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StickyPosition {
    pub(crate) block: BlockId,
    pub(crate) index: yrs::StickyIndex,
}

impl StickyPosition {
    pub fn block(&self) -> &BlockId {
        &self.block
    }
}
