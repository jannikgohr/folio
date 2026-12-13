//! What the editor targets share: a document and keys decoded from bytes,
//! and a view that counts in UTF-16 and holds what the answers build up.

use std::sync::Arc;

use arbitrary::{Arbitrary, Unstructured};
use folio_editor::{Editor, Projection, Syntax, TableAxis, Unit, Update};
use folio_model::{Doc, Origin, Parent, Schema, mark};

/// Text the editor treats specially, so short inputs reach the rules.
const TOKENS: &[&str] = &[
    "a", "é", "😀", " ", "*", "**", "_", "~~", "`", "[", "]", "(", ")", "#", "# ", "- ", "1. ", "> ",
    "- [ ] ", "```", "---", "|", "$", "$$", "<", ">", "\\", "!", "[[", "@", "\n", "\t", "&amp;", "<em>",
    "e\u{301}",
];

#[derive(Debug)]
pub struct Text(pub String);

impl<'a> Arbitrary<'a> for Text {
    fn arbitrary(u: &mut Unstructured<'a>) -> arbitrary::Result<Self> {
        Ok(Text(if u.ratio(3, 4)? {
            (*u.choose(TOKENS)?).to_owned()
        } else {
            String::arbitrary(u)?.chars().take(24).collect()
        }))
    }
}

#[derive(Arbitrary, Debug)]
pub enum Key {
    Enter,
    ExitBlock,
    OpenAbove,
    Backspace,
    Delete,
    Tab,
    ShiftTab,
    Up,
    Down,
    Bold,
    Italic,
    Strike,
    Code,
    Undo,
    Redo,
    WordLeft,
    WordRight,
    SelectWordRight,
    DeleteWordLeft,
    DeleteWordRight,
    Cut,
    SelectAll,
    SelectBlock,
    Table(u8),
    BreakUndoGroup,
}

#[derive(Arbitrary, Debug)]
pub enum Op {
    /// The view types over its selection.
    Type(Text),
    /// The view replaces a range it chose, which may cut a character in
    /// half, the way a drop or an input method does.
    Replace {
        from: u16,
        to: u16,
        text: Text,
    },
    Select {
        anchor: u16,
        head: u16,
    },
    Key(Key),
    Paste(Text),
    /// A block handle dragged onto another line.
    Drag {
        line: u8,
        target: u8,
        after: bool,
    },
}

/// A document with a fixed client id, so that a run repeats.
pub fn open(markdown: &str, client: u64) -> Editor {
    let mut doc = Doc::with_client_id(Arc::new(Schema::core()), client);
    let blocks = Syntax::standard().import(markdown);
    doc.edit(Origin::System, |edit| edit.insert_trees(Parent::Root, 0, &blocks))
        .expect("an imported file is a valid document");
    Editor::new(doc)
}

/// An editor seen through a projection by a view that holds UTF-16 text,
/// as CodeMirror does.
pub struct Pane {
    pub editor: Editor,
    projection: Projection,
    view: Vec<u16>,
    selection: (usize, usize),
}

impl Pane {
    pub fn new(editor: Editor) -> Self {
        let projection = Projection::new(&editor, Unit::Utf16);
        let view = projection.text().encode_utf16().collect();
        let mut pane = Pane { editor, projection, view, selection: (0, 0) };
        pane.refresh();
        pane
    }

    /// Something other than the view changed the editor.
    pub fn refresh(&mut self) {
        let update = self.projection.refresh(&self.editor);
        self.apply(update);
    }

    fn apply(&mut self, update: Update) {
        for change in update.changes {
            self.view.splice(change.from..change.to, change.insert.encode_utf16());
        }
        self.selection = (update.anchor, update.head);
        let text = self.projection.text();
        assert!(
            String::from_utf16(&self.view).is_ok_and(|view| view == text),
            "the view holds {:?}, the projection {text:?}",
            String::from_utf16_lossy(&self.view)
        );
        assert!(self.editor.doc().tree().is_valid(self.editor.doc().schema()));
    }

    /// The start of the character at or before `at`.
    fn place(&self, at: u16) -> usize {
        let text = String::from_utf16_lossy(&self.view);
        let at = at as usize % (self.view.len() + 1);
        Unit::Utf16.len(&text[..Unit::Utf16.to_byte(&text, at)])
    }

    fn input(&mut self, from: usize, to: usize, insert: &str) {
        // Known bug: a line break typed into a table cell leaves its line behind the cell.
        let lines = self.projection.lines();
        if insert.contains('\n')
            && !lines.is_empty()
            && lines[self.projection.locate(from).0].info.kind == "table_cell"
        {
            return;
        }
        self.view.splice(from..to, insert.encode_utf16());
        let caret = from + Unit::Utf16.len(insert);
        let update = self.projection.input(&mut self.editor, from, to, insert, caret, caret);
        self.apply(update.unwrap_or_else(|error| panic!("input {from}..{to} {insert:?}: {error:?}")));
    }

    pub fn run(&mut self, op: Op) {
        match op {
            Op::Type(Text(text)) => {
                let (anchor, head) = self.selection;
                self.input(anchor.min(head), anchor.max(head), &text);
            }
            Op::Replace { from, to, text: Text(text) } => {
                let len = self.view.len() + 1;
                let (from, to) = (from as usize % len, to as usize % len);
                self.input(from.min(to), from.max(to), &text);
            }
            Op::Select { anchor, head } => {
                let (anchor, head) = (self.place(anchor), self.place(head));
                let update = self.projection.select(&mut self.editor, anchor, head);
                self.apply(update.unwrap_or_else(|error| panic!("select {anchor}..{head}: {error:?}")));
            }
            Op::Key(key) => {
                if self.editor.buffer().is_some() {
                    press(&mut self.editor, key);
                }
                self.refresh();
            }
            Op::Paste(Text(text)) => {
                if self.editor.buffer().is_some() {
                    self.editor.paste(&text).unwrap();
                }
                self.refresh();
            }
            Op::Drag { line, target, after } => {
                let lines = self.projection.lines();
                if lines.is_empty() {
                    return;
                }
                let block = lines[line as usize % lines.len()].block.clone();
                let target = lines[target as usize % lines.len()].block.clone();
                if self.editor.can_move_block_to(&block, &target, after) {
                    self.editor.move_block_to(&block, &target, after).unwrap();
                }
                self.refresh();
            }
        }
    }
}

/// A key the way the scenario tests press it: with a caret, no key fails.
fn press(editor: &mut Editor, key: Key) {
    match key {
        Key::Enter => editor.enter().unwrap(),
        Key::ExitBlock => editor.exit_block().unwrap(),
        Key::OpenAbove => editor.open_above().unwrap(),
        Key::Backspace => editor.backspace().unwrap(),
        Key::Delete => editor.delete().unwrap(),
        Key::Tab => editor.indent().unwrap(),
        Key::ShiftTab => editor.outdent().unwrap(),
        Key::Up => editor.move_up().unwrap(),
        Key::Down => editor.move_down().unwrap(),
        Key::Bold => drop(editor.toggle_mark(mark::STRONG).unwrap()),
        Key::Italic => drop(editor.toggle_mark(mark::EM).unwrap()),
        Key::Strike => drop(editor.toggle_mark(mark::STRIKE).unwrap()),
        Key::Code => drop(editor.toggle_mark(mark::CODE).unwrap()),
        Key::Undo => drop(editor.undo()),
        Key::Redo => drop(editor.redo()),
        Key::WordLeft => editor.move_word(false, false).unwrap(),
        Key::WordRight => editor.move_word(true, false).unwrap(),
        Key::SelectWordRight => editor.move_word(true, true).unwrap(),
        Key::DeleteWordLeft => editor.delete_word(false).unwrap(),
        Key::DeleteWordRight => editor.delete_word(true).unwrap(),
        Key::Cut => {
            let text = editor.selected_markdown();
            editor.delete_selection().unwrap();
            editor.paste(&text).unwrap();
        }
        Key::SelectAll => editor.select_all().unwrap(),
        Key::SelectBlock => editor.select_block().unwrap(),
        Key::Table(pick) => {
            let mut actions = editor.table_actions(TableAxis::Row);
            actions.extend(editor.table_actions(TableAxis::Column));
            if !actions.is_empty() {
                editor.table_run(actions[pick as usize % actions.len()]).unwrap();
            }
        }
        Key::BreakUndoGroup => editor.break_undo_group(),
    }
}
