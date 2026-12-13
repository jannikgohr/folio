//! What the editor does to a file without being asked keeps what the file
//! means: a caret that passes through a block, and a replica built from
//! the encoded state.

#[path = "../../folio-markdown/tests/common/mod.rs"]
mod common;

use std::sync::Arc;

use common::{arb_markdown, html};
use folio_editor::{Editor, Projection, Syntax, Unit};
use folio_model::{Doc, Schema};
use proptest::prelude::*;

fn markdown(editor: &Editor) -> String {
    editor.syntax().export(&editor.doc().tree().to_blocks())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn a_caret_that_passes_through_every_block_changes_nothing(markdown_in in arb_markdown()) {
        let mut editor = Editor::open(&markdown_in, Syntax::standard());
        let before = markdown(&editor);
        let mut projection = Projection::new(&editor, Unit::Utf16);
        for index in 0..projection.lines().len() {
            let start = projection.starts()[index];
            projection.select(&mut editor, start, start).unwrap();
        }
        projection.select(&mut editor, 0, 0).unwrap();
        prop_assert_eq!(markdown(&editor), before);
    }

    /// The view rewrites a block when the caret leaves it. Typing a letter
    /// and taking it back writes the block from its buffer.
    #[test]
    fn a_letter_typed_and_deleted_in_every_block_changes_no_meaning(markdown_in in arb_markdown()) {
        let mut editor = Editor::open(&markdown_in, Syntax::standard());
        let before = markdown(&editor);
        // The caret enters every block from outside and lands behind its
        // prefix. At the start of "# a", "x" and Backspace leave the
        // paragraph "\# a".
        editor.blur();
        let mut projection = Projection::new(&editor, Unit::Utf16);
        for index in 0..projection.lines().len() {
            let start = projection.starts()[index];
            projection.select(&mut editor, start, start).unwrap();
            let (_, head) = projection.selection(&editor);
            projection.input(&mut editor, head, head, "x", head + 1, head + 1).unwrap();
            projection.input(&mut editor, head, head + 1, "", head, head).unwrap();
        }
        editor.blur();
        let after = markdown(&editor);
        prop_assert_eq!(html(&after), html(&before), "{:?} became {:?}", before, after);
    }

    #[test]
    fn a_replica_from_the_encoded_state_saves_the_same_file(markdown_in in arb_markdown()) {
        let editor = Editor::open(&markdown_in, Syntax::standard());
        let mut replica = Editor::with_syntax(Doc::new(Arc::new(Schema::core())), Syntax::standard());
        replica.apply_update(&editor.doc().encode_update(None).unwrap()).unwrap();
        prop_assert_eq!(markdown(&replica), markdown(&editor));
    }
}
