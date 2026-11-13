//! Headless editing for Folio: the session that owns a document, the
//! block buffer and the editing commands.

mod buffer;
mod commands;
mod editor;
pub mod scenario;
mod search;

pub use buffer::{BlockBuffer, BufferSelection, EditorError, Refresh};
pub use editor::{Editor, Selection};
pub use search::{FindBar, Match, SearchOptions};
