//! Headless editing for Folio: the session that owns a document, the
//! block buffer and the editing commands.

mod buffer;
mod commands;
mod complete;
mod editor;
mod host;
pub mod scenario;
mod search;

pub use buffer::{BlockBuffer, BufferSelection, EditorError, Refresh};
pub use complete::{CompletionItem, CompletionMenu, CompletionSource, Trigger, TriggerKind, find_trigger};
pub use editor::{Editor, Selection};
pub use host::{Highlighter, Token};
pub use search::{FindBar, Match, SearchOptions};
