//! Headless editing state for Folio. For now this is the block buffer.

mod buffer;

pub use buffer::{BlockBuffer, BufferSelection, EditorError, Refresh};
