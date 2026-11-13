//! The Folio document model: a block tree stored in Yrs, read through a
//! schema-aware repair pass.

mod block;
mod diff;
mod doc;
mod inline;
mod position;
mod schema;
mod tree;

pub use block::Block;
pub use doc::{Doc, Edit, ModelError, NewBlock, Origin, Parent, Result};
pub use inline::{Atom, Inline, MarkValue, Marks, Span, Unit, UnitKind, is_name, mark};
pub use position::{Affinity, Position, StickyPosition};
pub use schema::{Children, NodeSpec, Schema, TextKind, kind};
pub use tree::{AttrValue, Attrs, BlockId, Node, RawBlock, RawDoc, Tree, repair};
