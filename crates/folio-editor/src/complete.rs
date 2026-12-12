//! Completion for wikilinks and mentions, and the slash menu.
//!
//! A trigger is `[[` or `@` in front of the caret with a query behind it,
//! or `/` at the start of a block.
//! It is worked out from the buffer and the caret each time it is asked
//! for, so it cannot drift from the text. The only thing remembered is
//! that the user closed the menu on a trigger, until the caret leaves it.
//!
//! The host supplies the items through [`CompletionSource`]. The menu's
//! state is [`CompletionMenu`], which a view draws below the caret.

use folio_model::BlockId;

use crate::buffer::{BufferSelection, EditorError};
use crate::editor::Editor;
use crate::slash::BlockCommand;

/// The longest query a trigger may have. Past it, the text is prose that
/// happens to follow a marker.
const WIKILINK_QUERY: usize = 80;
const MENTION_QUERY: usize = 64;
const SLASH_QUERY: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggerKind {
    /// `[[` and a note title.
    Wikilink,
    /// `@` and a user name.
    Mention,
    /// `/` at the start of a block and the name of a command.
    Slash,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trigger {
    pub kind: TriggerKind,
    /// The buffer offset of the first character of the marker.
    pub start: usize,
    /// What stands between the marker and the caret.
    pub query: String,
    /// Where the text that a committed item replaces ends. This is past
    /// the caret when the caret is inside a trigger that is complete
    /// already, so that nothing of it is left behind.
    pub end: usize,
}

/// The wikilink trigger in front of the caret: the nearest `[[` on the
/// line with no `]` between it and the caret.
fn wikilink(text: &str, caret: usize) -> Option<Trigger> {
    let before = &text[..caret];
    let mut count = 0;
    let mut start = None;
    for (at, c) in before.char_indices().rev() {
        match c {
            '\n' | ']' => return None,
            '[' if before[..at].ends_with('[') => {
                start = Some(at - 1);
                break;
            }
            '[' => return None,
            _ => count += 1,
        }
        if count > WIKILINK_QUERY {
            return None;
        }
    }
    let start = start?;
    // The rest of a link that is closed already goes with it.
    let after = &text[caret..];
    let end = match after.find(['[', ']', '\n']) {
        Some(at) if after[at..].starts_with("]]") => caret + at + 2,
        _ => caret,
    };
    Some(Trigger { kind: TriggerKind::Wikilink, start, query: before[start + 2..].to_owned(), end })
}

/// The mention trigger in front of the caret: an `@` at the start of a
/// line or behind a blank, with a query that has no blank or bracket.
fn mention(text: &str, caret: usize) -> Option<Trigger> {
    let before = &text[..caret];
    let mut count = 0;
    let mut start = None;
    for (at, c) in before.char_indices().rev() {
        match c {
            // A word in front makes it an email address, and a bracket a
            // mention that is written out already.
            '@' if before[..at].chars().next_back().is_none_or(char::is_whitespace) => {
                start = Some(at);
                break;
            }
            '@' | '[' | ']' | '(' | ')' => return None,
            c if c.is_whitespace() => return None,
            _ => count += 1,
        }
        if count > MENTION_QUERY {
            return None;
        }
    }
    let start = start?;
    let after = &text[caret..];
    let end = caret + after.find(|c: char| c.is_whitespace() || c == '@').unwrap_or(after.len());
    Some(Trigger { kind: TriggerKind::Mention, start, query: before[start + 1..].to_owned(), end })
}

/// The slash trigger: a `/` that opens the block, with letters and digits
/// up to the caret. A slash anywhere else is a slash.
fn slash(text: &str, caret: usize) -> Option<Trigger> {
    let query = text[..caret].strip_prefix('/')?;
    let fits = query.chars().count() <= SLASH_QUERY && query.chars().all(char::is_alphanumeric);
    fits.then(|| Trigger { kind: TriggerKind::Slash, start: 0, query: query.to_owned(), end: caret })
}

/// The trigger the caret is in, if any. At most one kind fires for any
/// text.
pub fn find_trigger(text: &str, caret: usize) -> Option<Trigger> {
    mention(text, caret).or_else(|| wikilink(text, caret)).or_else(|| slash(text, caret))
}

impl Editor {
    /// The trigger at the caret: none in code, with a selection, or after
    /// the user closed the menu on this very trigger.
    pub fn trigger(&self) -> Option<Trigger> {
        let found = self.buffer.as_ref().and_then(|buffer| {
            let selection = buffer.selection();
            let open = selection.anchor == selection.head && self.far_anchor.is_none();
            let in_code = buffer.parsed().constructs.iter().any(|construct| {
                matches!(&construct.kind, folio_markdown::ConstructKind::Mark(name) if name == folio_model::mark::CODE)
                    && construct.range.start < selection.head
                    && selection.head <= construct.range.end
            });
            let kind = self.doc.kind(buffer.block()).unwrap_or_default();
            let rich = self.doc.schema().spec(&kind).text == folio_model::TextKind::Rich;
            // The prefix of a heading belongs to no trigger.
            let from = buffer.content_start();
            (open && rich && !in_code && selection.head >= from)
                .then(|| find_trigger(&buffer.text()[from..], selection.head - from))
                .flatten()
                .map(|trigger| Trigger { start: trigger.start + from, end: trigger.end + from, ..trigger })
                // A cell of a table stays a cell.
                .filter(|trigger| trigger.kind != TriggerKind::Slash || kind != folio_model::kind::TABLE_CELL)
                .map(|trigger| (buffer.block().clone(), trigger))
        });
        let place = found.as_ref().map(|(block, trigger)| (block.clone(), trigger.start));
        if place != self.dismissed.borrow().clone() {
            // The caret left the trigger that was closed, so the next one
            // opens again.
            self.dismissed.replace(None);
        }
        found.filter(|_| self.dismissed.borrow().is_none()).map(|(_, trigger)| trigger)
    }

    /// Close the menu on the trigger at the caret. It stays closed until
    /// the caret leaves that trigger.
    pub fn dismiss_trigger(&mut self) {
        let Some(buffer) = self.buffer.as_ref() else { return };
        if let Some(trigger) = self.trigger() {
            self.dismissed.replace(Some((buffer.block().clone(), trigger.start)));
        }
    }

    /// Replace the trigger at the caret with Markdown, such as a link to
    /// the note that was picked. Returns whether there was a trigger.
    pub fn commit_trigger(&mut self, markdown: &str) -> Result<bool, EditorError> {
        let Some(trigger) = self.trigger() else { return Ok(false) };
        self.change(false, |editor| {
            let buffer = editor.buffer.as_mut().ok_or(EditorError::NoFocus)?;
            buffer.replace(&mut editor.doc, trigger.start..trigger.end, markdown)?;
            let caret = BufferSelection::caret(trigger.start + markdown.len());
            buffer.set_selection(&editor.doc, caret)
        })?;
        Ok(true)
    }
}

/// One thing a menu offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionItem {
    /// What the menu shows.
    pub label: String,
    /// What happens when the item is picked.
    pub action: Action,
}

impl CompletionItem {
    /// An item that puts Markdown in the place of the trigger.
    pub fn insert(label: impl Into<String>, markdown: impl Into<String>) -> Self {
        CompletionItem { label: label.into(), action: Action::Insert(markdown.into()) }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// The Markdown that replaces the trigger.
    Insert(String),
    /// The trigger goes and the block at the caret changes.
    Command(BlockCommand),
}

/// What the host knows: the notes a wikilink can point to and the users a
/// mention can name. For the slash menu it may add items of its own, which
/// follow the built-in ones.
pub trait CompletionSource {
    fn items(&self, kind: TriggerKind, query: &str) -> Vec<CompletionItem>;
}

/// The state of the completion menu.
#[derive(Clone, Debug, Default)]
pub struct CompletionMenu {
    trigger: Option<Trigger>,
    items: Vec<CompletionItem>,
    highlight: usize,
}

impl CompletionMenu {
    pub fn is_open(&self) -> bool {
        self.trigger.is_some()
    }

    pub fn trigger(&self) -> Option<&Trigger> {
        self.trigger.as_ref()
    }

    pub fn items(&self) -> &[CompletionItem] {
        &self.items
    }

    /// The item Enter picks.
    pub fn highlight(&self) -> usize {
        self.highlight
    }

    /// Bring the menu up to date after anything changed. The highlight
    /// goes back to the top when the query changed.
    pub fn update(&mut self, editor: &Editor, source: &dyn CompletionSource) {
        let trigger = editor.trigger();
        let same_query = match (&self.trigger, &trigger) {
            (Some(old), Some(new)) => old.kind == new.kind && old.query == new.query,
            _ => false,
        };
        if !same_query {
            self.highlight = 0;
            self.items = trigger.as_ref().map_or_else(Vec::new, |trigger| {
                let mut items = match trigger.kind {
                    TriggerKind::Slash => crate::slash::slash_items(&trigger.query),
                    _ => Vec::new(),
                };
                items.extend(source.items(trigger.kind, &trigger.query));
                items
            });
        }
        self.trigger = trigger;
    }

    /// Put the highlight on an item, as a pointer over it does.
    pub fn highlight_at(&mut self, index: usize) {
        if index < self.items.len() {
            self.highlight = index;
        }
    }

    /// Move the highlight up or down, around the ends.
    pub fn step(&mut self, down: bool) {
        let count = self.items.len();
        if count > 0 {
            self.highlight = (self.highlight + if down { 1 } else { count - 1 }) % count;
        }
    }

    /// Put the highlighted item in place of the trigger. Returns whether
    /// there was one.
    pub fn commit(&mut self, editor: &mut Editor) -> Result<bool, EditorError> {
        let Some(item) = self.items.get(self.highlight).filter(|_| self.is_open()) else { return Ok(false) };
        let done = match &item.action {
            Action::Insert(markdown) => editor.commit_trigger(markdown)?,
            Action::Command(command) => editor.commit_command(command)?,
        };
        self.trigger = None;
        Ok(done)
    }

    /// Close the menu until the caret leaves the trigger.
    pub fn dismiss(&mut self, editor: &mut Editor) {
        editor.dismiss_trigger();
        self.trigger = None;
    }
}

/// Used to key a closed trigger: the block and where the marker starts.
pub(crate) type Dismissed = Option<(BlockId, usize)>;

#[cfg(test)]
mod tests {
    use super::*;

    /// The trigger for a text with `|` at the caret.
    fn at(marked: &str) -> Option<Trigger> {
        let caret = marked.find('|').expect("the caret is marked");
        find_trigger(&marked.replace('|', ""), caret)
    }

    fn start(marked: &str, kind: TriggerKind) -> Option<usize> {
        at(marked).filter(|trigger| trigger.kind == kind).map(|trigger| trigger.start)
    }

    #[test]
    fn a_wikilink_opens_behind_two_brackets() {
        use TriggerKind::Wikilink;
        assert_eq!(start("[[|", Wikilink), Some(0));
        assert_eq!(start("[[Note Ti|", Wikilink), Some(0));
        assert_eq!(start("text [[Note Ti|", Wikilink), Some(5));
        // Inside a link that is closed already, to point it elsewhere.
        assert_eq!(start("[[Note Ti|tle]]", Wikilink), Some(0));
        assert_eq!(start("[|", Wikilink), None);
        assert_eq!(start("|", Wikilink), None);
        assert_eq!(start("[Note|", Wikilink), None);
        // Behind a closed link the caret is in no link.
        assert_eq!(start("[[Note]] |", Wikilink), None);
        assert_eq!(start("[[one]] [[tw|", Wikilink), Some(8));
        assert_eq!(start("[[\nquery|", Wikilink), None);
        assert_eq!(start(&format!("[[{}|", "x".repeat(80)), Wikilink), Some(0));
        assert_eq!(start(&format!("[[{}|", "x".repeat(81)), Wikilink), None);
    }

    #[test]
    fn a_wikilink_takes_its_closing_brackets_along() {
        assert_eq!(at("[[Note Ti|tle]]").unwrap().end, 14);
        assert_eq!(at("[[Note Ti|").unwrap().end, 9);
        assert_eq!(at("[[Note Ti| [[other]]").unwrap().end, 9);
        assert_eq!(at("[[Note Ti|tle] x").unwrap().end, 9);
        assert_eq!(at("[[Note Ti|tle]]").unwrap().query, "Note Ti");
    }

    #[test]
    fn a_mention_opens_behind_an_at_sign() {
        use TriggerKind::Mention;
        assert_eq!(start("@|", Mention), Some(0));
        assert_eq!(start("@ali|", Mention), Some(0));
        assert_eq!(start("hi @ali|", Mention), Some(3));
        assert_eq!(start("mail@exam|", Mention), None, "an email address");
        assert_eq!(start("[@ali|ce](user:alice)", Mention), None, "a mention that is written out");
        assert_eq!(start("[@alice](user:ali|ce)", Mention), None);
        assert_eq!(start("@alice bob|", Mention), None);
        assert_eq!(start("@[[No|", Mention), None);
        assert_eq!(start("@]x|", Mention), None);
        assert_eq!(start("@alice\nbob|", Mention), None);
        assert_eq!(start("|@alice", Mention), None);
        assert_eq!(start(&format!("@{}|", "x".repeat(64)), Mention), Some(0));
        assert_eq!(start(&format!("@{}|", "x".repeat(65)), Mention), None);
    }

    #[test]
    fn a_mention_takes_the_rest_of_its_word_along() {
        assert_eq!(at("@ali|ce").unwrap().end, 6);
        assert_eq!(at("@ali|ce there").unwrap().end, 6);
        assert_eq!(at("@ali|ce@bob").unwrap().end, 6);
        assert_eq!(at("@ali|ce\nnext").unwrap().end, 6);
    }

    #[test]
    fn the_two_never_open_together() {
        // `find_trigger` returns one trigger by construction. What matters
        // is which one, where both markers are in play.
        for (marked, kind) in [
            ("@[[No|", Some(TriggerKind::Wikilink)),
            ("[[@ali|", Some(TriggerKind::Wikilink)),
            ("[[No|", Some(TriggerKind::Wikilink)),
            ("@ali|", Some(TriggerKind::Mention)),
            ("[[@|", Some(TriggerKind::Wikilink)),
            ("@[|", None),
        ] {
            assert_eq!(at(marked).map(|trigger| trigger.kind), kind, "{marked:?}");
        }
    }
}
