//! Headless editing state for Folio. For now this is the editing session
//! and its block buffer.

mod buffer;
mod editor;

pub use buffer::{BlockBuffer, BufferSelection, EditorError, Refresh};
pub use editor::Editor;
