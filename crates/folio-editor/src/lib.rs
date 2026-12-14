//! Headless editing for Folio: the session that owns a document, the
//! block buffer and the editing commands.

mod buffer;
mod callout;
mod commands;
mod complete;
mod diagnostics;
mod editor;
mod host;
mod input;
mod look;
mod outline;
mod projection;
pub mod scenario;
mod search;
mod slash;
mod sync;
mod table;
mod toolbar;
mod tools;

pub use buffer::{BlockBuffer, BufferSelection, EditorError, Refresh};
pub use callout::{Callout, Tone};
pub use commands::DropPlace;
pub use complete::{
    Action, CompletionItem, CompletionMenu, CompletionSource, Trigger, TriggerKind, find_trigger,
};
pub use diagnostics::{ATOM, Diagnostic, Finding, Segment, Severity};
pub use editor::{Editor, Selection, note_syntax, seed_update};
pub use folio_markdown::{InlineSyntax, Syntax};
pub use host::{Assets, Checker, Formula, Highlighter, MathRenderer, Picture, SoftKeyboard, Token};
pub use input::InputState;
pub use look::{Decoration, Look, decorate};
pub use outline::{Heading, headings};
pub use projection::{Cell, Change, Line, LineInfo, Projection, Unit, Update};
pub use search::{FindBar, Match, SearchOptions};
pub use slash::{BlockCommand, slash_items, slash_matches};
pub use table::{TableAction, TableAxis, TableMenu, TablePosition};
pub use toolbar::{LinkPopover, ToolbarItem};
pub use tools::{Tool, ToolState};
