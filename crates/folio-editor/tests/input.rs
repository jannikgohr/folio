//! Input from a keyboard that edits the text itself, as on Android.

use folio_editor::scenario::{self, load};
use folio_editor::{BufferSelection, Editor, InputState};
use proptest::prelude::*;

/// The document without the line break at its end.
fn show(editor: &Editor) -> String {
    scenario::show(editor).trim_end_matches('\n').to_owned()
}

/// A keyboard the way Android has them: it keeps its own copy of the
/// text, changes it and tells the editor.
struct Keyboard {
    state: InputState,
    /// How often the editor made something else of the text and the
    /// keyboard had to read it again.
    restarts: usize,
}

impl Keyboard {
    fn open(editor: &Editor) -> Self {
        Keyboard { state: editor.input_state().unwrap(), restarts: 0 }
    }

    /// Put text in place of what is being composed, or of the selection.
    fn put(&mut self, editor: &mut Editor, text: &str, composing: bool) {
        let range = self.state.composing.take().unwrap_or_else(|| self.state.selection.range());
        self.state.text.replace_range(range.clone(), text);
        let end = range.start + text.len();
        self.state.selection = BufferSelection::caret(end);
        self.state.composing = composing.then_some(range.start..end);
        self.send(editor);
    }

    /// The word so far, still open to change.
    fn compose(&mut self, editor: &mut Editor, text: &str) {
        self.put(editor, text, true);
    }

    fn commit(&mut self, editor: &mut Editor, text: &str) {
        self.put(editor, text, false);
    }

    /// Type a word letter by letter the way a keyboard with suggestions
    /// does, then a blank.
    fn word(&mut self, editor: &mut Editor, word: &str) {
        for end in word.char_indices().map(|(at, c)| at + c.len_utf8()) {
            self.compose(editor, &word[..end]);
        }
        self.commit(editor, &format!("{word} "));
    }

    /// Delete characters in front of the caret.
    fn delete_before(&mut self, editor: &mut Editor, count: usize) {
        let end = self.state.selection.range().start;
        let start = self.state.text[..end].char_indices().rev().nth(count - 1).map_or(0, |(at, _)| at);
        self.state.text.replace_range(start..end, "");
        self.state.selection = BufferSelection::caret(start);
        self.state.composing = None;
        self.send(editor);
    }

    fn send(&mut self, editor: &mut Editor) {
        if !editor.apply_input(&self.state).unwrap() {
            self.state = editor.input_state().unwrap();
            self.restarts += 1;
        }
    }
}

#[test]
fn a_composed_word_is_typed_letter_by_letter() {
    let mut editor = load("say |");
    let mut keyboard = Keyboard::open(&editor);
    keyboard.word(&mut editor, "hello");
    assert_eq!(show(&editor), "say hello |");
    assert_eq!(keyboard.restarts, 0);

    // The word and its blank are one step back.
    editor.undo();
    assert_eq!(show(&editor), "say |");
}

#[test]
fn a_correction_replaces_the_word_before_the_caret() {
    let mut editor = load("teh|");
    let mut keyboard = Keyboard::open(&editor);
    keyboard.state.composing = Some(0..3);
    keyboard.commit(&mut editor, "the ");
    assert_eq!(show(&editor), "the |");

    // A word further back, with the caret left where it was.
    let mut editor = load("teh quick fox|");
    let mut keyboard = Keyboard::open(&editor);
    keyboard.state.text.replace_range(0..3, "the");
    keyboard.send(&mut editor);
    assert_eq!(show(&editor), "the quick fox|");
    assert_eq!(keyboard.restarts, 0);
}

#[test]
fn letters_that_repeat_land_at_the_caret() {
    let mut editor = load("a|a");
    let mut keyboard = Keyboard::open(&editor);
    keyboard.commit(&mut editor, "a");
    assert_eq!(show(&editor), "aa|a");
    keyboard.delete_before(&mut editor, 1);
    assert_eq!(show(&editor), "a|a");
    assert_eq!(keyboard.restarts, 0);
}

#[test]
fn a_line_break_splits_the_block() {
    let mut editor = load("- one|two");
    let mut keyboard = Keyboard::open(&editor);
    keyboard.commit(&mut editor, "\n");
    assert_eq!(show(&editor), "- one\n- |two");
    // The keyboard now edits the new block.
    assert_eq!(keyboard.state.text, "two");
    assert_eq!(keyboard.restarts, 1);

    // A correction and a line break behind it, told in one go.
    let mut editor = load("# say ok|");
    let mut keyboard = Keyboard::open(&editor);
    keyboard.state.text = "# say OK\nNew".to_owned();
    keyboard.state.selection = BufferSelection::caret(12);
    keyboard.send(&mut editor);
    assert_eq!(show(&editor), "# say OK\n\nNew|");

    // In code a line break is a character like any other.
    let mut editor = load("```\na|\n```");
    let mut keyboard = Keyboard::open(&editor);
    keyboard.commit(&mut editor, "\n");
    keyboard.commit(&mut editor, "b");
    assert_eq!(show(&editor), "```\na\nb|\n```");
}

#[test]
fn typing_does_what_keys_do() {
    // A list marker and its blank turn the paragraph into a list item.
    let mut editor = load("|");
    let mut keyboard = Keyboard::open(&editor);
    keyboard.commit(&mut editor, "-");
    keyboard.commit(&mut editor, " ");
    assert_eq!(show(&editor), "- |");
    assert_eq!(keyboard.state.text, "");

    // A bracket brings its partner.
    keyboard.commit(&mut editor, "(");
    assert_eq!(show(&editor), "- (|)");
    assert_eq!(keyboard.state.text, "()");
    keyboard.delete_before(&mut editor, 1);
    assert_eq!(show(&editor), "- |");
}

#[test]
fn markers_typed_by_the_keyboard_become_marks() {
    let mut editor = load("|");
    let mut keyboard = Keyboard::open(&editor);
    for word in ["a", "**bold**", "b"] {
        keyboard.word(&mut editor, word);
    }
    keyboard.delete_before(&mut editor, 1);
    assert_eq!(show(&editor), "a **bold** b|");
    assert_eq!(keyboard.restarts, 0);
}

#[test]
fn a_selection_is_typed_over() {
    let mut editor = load("one «two| three");
    let mut keyboard = Keyboard::open(&editor);
    keyboard.commit(&mut editor, "2");
    assert_eq!(show(&editor), "one 2| three");

    let mut editor = load("one «two| three");
    let mut keyboard = Keyboard::open(&editor);
    keyboard.state.text.replace_range(4..7, "");
    keyboard.state.selection = BufferSelection::caret(4);
    keyboard.send(&mut editor);
    assert_eq!(show(&editor), "one | three");

    // The keyboard sees only the block of the head. What it types still
    // replaces the whole selection.
    let mut editor = load("o«ne\n\ntwo\n\nth|ree");
    let mut keyboard = Keyboard::open(&editor);
    assert_eq!(keyboard.state.text, "three");
    assert_eq!(keyboard.state.selection, BufferSelection::caret(2));
    keyboard.commit(&mut editor, "x");
    assert_eq!(show(&editor), "ox|ree");
    assert_eq!(keyboard.state.text, "oxree");
}

#[test]
fn the_keyboard_moves_the_caret_and_selects() {
    let mut editor = load("one two|");
    let mut keyboard = Keyboard::open(&editor);
    keyboard.state.selection = BufferSelection { anchor: 0, head: 3 };
    keyboard.send(&mut editor);
    assert_eq!(show(&editor), "«one| two");
    assert_eq!(keyboard.restarts, 0);
}

#[test]
fn characters_of_several_bytes_stay_whole() {
    let mut editor = load("é|");
    let mut keyboard = Keyboard::open(&editor);
    // `é` and `è` share their first byte.
    keyboard.delete_before(&mut editor, 1);
    keyboard.commit(&mut editor, "è");
    keyboard.commit(&mut editor, "👍🏽");
    assert_eq!(show(&editor), "è👍🏽|");
    keyboard.state.text = "èé".to_owned();
    keyboard.state.selection = BufferSelection::caret(4);
    keyboard.send(&mut editor);
    assert_eq!(show(&editor), "èé|");

    // An offset inside a character is refused.
    keyboard.state.selection = BufferSelection::caret(1);
    assert!(editor.apply_input(&keyboard.state).is_err());
}

#[derive(Clone, Debug)]
enum Step {
    Compose(String),
    Commit(String),
    Delete(usize),
    Select(usize, usize),
    Rewrite(usize, usize, String),
}

fn step() -> impl Strategy<Value = Step> {
    let text = || "[a-c *_`\\[\\]()\n|#>é-]{0,4}";
    prop_oneof![
        text().prop_map(Step::Compose),
        text().prop_map(Step::Commit),
        (1..4usize).prop_map(Step::Delete),
        (0..40usize, 0..40usize).prop_map(|(anchor, head)| Step::Select(anchor, head)),
        (0..40usize, 0..40usize, text()).prop_map(|(start, end, text)| Step::Rewrite(start, end, text)),
    ]
}

/// The character boundary at or before `at`.
fn floor(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

proptest! {
    /// Whatever a keyboard does, the editor either holds what the
    /// keyboard holds or says that it does not, and the document stays
    /// one that can be written and read.
    #[test]
    fn any_input_leaves_editor_and_keyboard_in_step(
        start in "[a-c *\n-]{0,12}",
        steps in prop::collection::vec(step(), 0..24),
    ) {
        let mut editor = load(&format!("{}|", start.trim_end()));
        let mut keyboard = Keyboard::open(&editor);
        for step in steps {
            let text = keyboard.state.text.clone();
            match step {
                Step::Compose(text) => keyboard.compose(&mut editor, &text),
                Step::Commit(text) => keyboard.commit(&mut editor, &text),
                Step::Delete(count) => keyboard.delete_before(&mut editor, count),
                Step::Select(anchor, head) => {
                    keyboard.state.selection =
                        BufferSelection { anchor: floor(&text, anchor), head: floor(&text, head) };
                    keyboard.state.composing = None;
                    keyboard.send(&mut editor);
                }
                Step::Rewrite(start, end, with) => {
                    let (start, end) = (floor(&text, start.min(end)), floor(&text, start.max(end)));
                    keyboard.state.text.replace_range(start..end, &with);
                    keyboard.state.selection = BufferSelection::caret(start + with.len());
                    keyboard.state.composing = None;
                    keyboard.send(&mut editor);
                }
            }
            let now = editor.input_state().unwrap();
            prop_assert_eq!(&now.text, &keyboard.state.text);
            prop_assert_eq!(now.selection, keyboard.state.selection);
            let markdown = folio_markdown::export(&editor.doc().tree().to_blocks());
            let again = folio_markdown::export(&folio_markdown::import(&markdown));
            prop_assert_eq!(markdown, again);
        }
    }
}
