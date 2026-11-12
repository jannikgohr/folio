use std::sync::Arc;

use folio_editor::{BlockBuffer, BufferSelection, EditorError, Refresh};
use folio_markdown::{parse_inline, serialize_inline};
use folio_model::{
    Affinity, BlockId, Doc, Inline, MarkValue, Marks, NewBlock, Origin, Parent, Position, Schema, kind, mark,
};
use proptest::prelude::*;

fn doc(client: u64) -> Doc {
    Doc::with_client_id(Arc::new(Schema::core()), client)
}

fn paragraph(doc: &Doc, text: &str) -> BlockId {
    let content = parse_inline(text).content;
    doc.edit(Origin::Local, |edit| {
        edit.insert_block(Parent::Root, u32::MAX, NewBlock::new(kind::PARAGRAPH).text(content)).unwrap()
    })
}

fn open_at_end(doc: &Doc, block: &BlockId) -> BlockBuffer {
    BlockBuffer::open(doc, &Position::new(block.clone(), u32::MAX, Affinity::After)).unwrap()
}

fn sync(a: &Doc, b: &Doc) {
    let to_b = a.encode_update(Some(&b.state_vector())).unwrap();
    let to_a = b.encode_update(Some(&a.state_vector())).unwrap();
    b.apply_update(&to_b).unwrap();
    a.apply_update(&to_a).unwrap();
}

fn marks(names: &[&str]) -> Marks {
    names.iter().map(|name| ((*name).to_owned(), MarkValue::On)).collect()
}

fn strong(text: &str) -> Inline {
    let mut inline = Inline::new();
    inline.push_text(text, &marks(&[mark::STRONG]));
    inline
}

#[test]
fn typing_markers_turns_literal_text_into_a_mark() {
    let doc = doc(1);
    let block = paragraph(&doc, "");
    let mut buffer = open_at_end(&doc, &block);

    for (typed, stored) in [("*", "*"), ("*", "**"), ("b", "**b"), ("o", "**bo")] {
        buffer.insert(&doc, typed).unwrap();
        assert_eq!(doc.inline(&block), Some(Inline::plain(stored)), "peers see literal text until it parses");
    }
    buffer.insert(&doc, "**").unwrap();
    assert_eq!(buffer.text(), "**bo**");
    assert_eq!(doc.inline(&block), Some(strong("bo")));
    assert_eq!(buffer.selection(), BufferSelection::caret(6));

    // Deleting one closing star leaves an emphasis and a literal star.
    buffer.backspace(&doc).unwrap();
    assert_eq!(buffer.text(), "**bo*");
    let mut expected = Inline::plain("*");
    expected.push_text("bo", &marks(&[mark::EM]));
    assert_eq!(doc.inline(&block), Some(expected));
}

#[test]
fn opening_a_block_does_not_change_it() {
    let doc = doc(1);
    let block = paragraph(&doc, "a **b** `c` [d](u) [[Note]] \\*e*");
    let before = doc.state_vector();
    let buffer = open_at_end(&doc, &block);
    assert_eq!(buffer.text(), "a **b** `c` [d](u) [[Note]] \\*e*");
    assert_eq!(doc.state_vector(), before);
}

#[test]
fn the_caret_opens_on_the_side_its_affinity_names() {
    let doc = doc(1);
    let block = paragraph(&doc, "a **b** c");
    let open = |offset, affinity| {
        BlockBuffer::open(&doc, &Position::new(block.clone(), offset, affinity)).unwrap().selection().head
    };
    assert_eq!(open(2, Affinity::Before), 2, "outside the bold");
    assert_eq!(open(2, Affinity::After), 4, "inside the bold");
    assert_eq!(open(3, Affinity::Before), 5);
    assert_eq!(open(3, Affinity::After), 7);
}

#[test]
fn a_remote_edit_rebuilds_the_buffer_and_keeps_unparsed_markers() {
    let (a, b) = (doc(1), doc(2));
    let block = paragraph(&a, "see ");
    sync(&a, &b);

    let mut ours = open_at_end(&a, &block);
    ours.insert(&a, "**bol").unwrap();

    let mut theirs = BlockBuffer::open(&b, &Position::new(block.clone(), 0, Affinity::After)).unwrap();
    theirs.insert(&b, "Now ").unwrap();
    sync(&a, &b);

    assert_eq!(ours.refresh(&a), Refresh::Rebuilt);
    assert_eq!(ours.text(), "Now see **bol");
    assert_eq!(ours.selection(), BufferSelection::caret(13), "the caret stays behind what was typed");
    assert_eq!(theirs.refresh(&b), Refresh::Rebuilt);
    assert_eq!(theirs.text(), "Now see **bol");
    assert_eq!(theirs.selection(), BufferSelection::caret(4));

    ours.insert(&a, "d**").unwrap();
    sync(&a, &b);
    theirs.refresh(&b);
    assert_eq!(theirs.text(), "Now see **bold**");
    assert_eq!(a.inline(&block), b.inline(&block));
}

#[test]
fn a_buffer_nothing_touched_keeps_its_spelling() {
    let (a, b) = (doc(1), doc(2));
    let block = paragraph(&a, "");
    let other = paragraph(&a, "other");
    sync(&a, &b);

    let mut buffer = open_at_end(&a, &block);
    buffer.insert(&a, "__bold__ and \\_").unwrap();
    b.edit(Origin::Local, |edit| edit.set_inline(&other, &Inline::plain("changed"))).unwrap();
    sync(&a, &b);

    assert_eq!(buffer.refresh(&a), Refresh::Unchanged);
    assert_eq!(buffer.text(), "__bold__ and \\_");
}

#[test]
fn a_stale_buffer_refuses_edits_and_a_deleted_block_is_reported() {
    let (a, b) = (doc(1), doc(2));
    let block = paragraph(&a, "text");
    sync(&a, &b);
    let mut buffer = open_at_end(&a, &block);

    b.edit(Origin::Local, |edit| edit.set_inline(&block, &Inline::plain("text!"))).unwrap();
    sync(&a, &b);
    assert_eq!(buffer.insert(&a, "x"), Err(EditorError::Stale));
    assert_eq!(buffer.refresh(&a), Refresh::Rebuilt);
    buffer.insert(&a, "x").unwrap();
    assert_eq!(a.inline(&block), Some(Inline::plain("textx!")));

    b.edit(Origin::Local, |edit| edit.remove_block(&block)).unwrap();
    sync(&a, &b);
    assert_eq!(buffer.refresh(&a), Refresh::Gone);
}

#[test]
fn ranges_that_split_a_character_are_rejected() {
    let doc = doc(1);
    let block = paragraph(&doc, "é");
    let mut buffer = open_at_end(&doc, &block);
    assert_eq!(buffer.replace(&doc, 1..2, ""), Err(EditorError::InvalidRange(1..2)));
    assert_eq!(buffer.replace(&doc, 0..9, ""), Err(EditorError::InvalidRange(0..9)));
}

/// One edit: where, how many characters to delete, what to type.
#[derive(Clone, Debug)]
struct Stroke {
    at: prop::sample::Index,
    delete: usize,
    text: String,
}

fn arb_stroke(alphabet: &'static str, max_delete: usize) -> impl Strategy<Value = Stroke> {
    (any::<prop::sample::Index>(), 0..=max_delete, alphabet).prop_map(|(at, delete, text)| Stroke {
        at,
        delete,
        text,
    })
}

#[derive(Clone, Debug)]
enum Step {
    Ours(Stroke),
    Theirs(Stroke),
    Sync,
}

fn arb_steps(alphabet: &'static str, max_delete: usize) -> impl Strategy<Value = Vec<Step>> {
    let step = prop_oneof![
        3 => arb_stroke(alphabet, max_delete).prop_map(Step::Ours),
        3 => arb_stroke(alphabet, max_delete).prop_map(Step::Theirs),
        1 => Just(Step::Sync),
    ];
    prop::collection::vec(step, 0..24)
}

/// A buffer under test. `rebuilt` is set while the text comes from a
/// rebuild that no local edit has followed yet.
struct Replica {
    doc: Doc,
    buffer: BlockBuffer,
    rebuilt: bool,
}

impl Replica {
    fn apply(&mut self, stroke: &Stroke) -> Result<(), TestCaseError> {
        let text = self.buffer.text();
        let boundaries: Vec<usize> =
            (0..=text.len()).filter(|offset| text.is_char_boundary(*offset)).collect();
        let start = stroke.at.index(boundaries.len());
        let end = (start + stroke.delete).min(boundaries.len() - 1);
        self.buffer.replace(&self.doc, boundaries[start]..boundaries[end], &stroke.text).unwrap();
        self.rebuilt = false;
        check(&self.doc, &self.buffer, false)
    }

    fn refresh(&mut self) -> Result<(), TestCaseError> {
        self.rebuilt |= self.buffer.refresh(&self.doc) == Refresh::Rebuilt;
        check(&self.doc, &self.buffer, self.rebuilt)
    }
}

/// The rules a buffer keeps. While the buffer is in step with the block,
/// the document holds exactly `parse(buffer)`. A rebuild after a merge may
/// leave out marks Markdown cannot express, until the next edit writes
/// that back. It never loses or adds a character.
fn check(doc: &Doc, buffer: &BlockBuffer, rebuilt: bool) -> Result<(), TestCaseError> {
    let stored = doc.inline(buffer.block()).unwrap();
    let parsed = parse_inline(buffer.text()).content;
    if rebuilt {
        prop_assert_eq!(buffer.text(), serialize_inline(&stored));
        prop_assert_eq!(parsed.without_marks(), stored.without_marks(), "no character is lost or added");
    } else {
        prop_assert_eq!(&parsed, &stored, "the document holds parse(buffer)");
    }
    let selection = buffer.selection();
    prop_assert!(buffer.text().is_char_boundary(selection.anchor));
    prop_assert!(buffer.text().is_char_boundary(selection.head));
    Ok(())
}

fn run(steps: &[Step], start: &str) -> Result<(Doc, BlockId), TestCaseError> {
    let (a, b) = (doc(1), doc(2));
    let block = paragraph(&a, start);
    sync(&a, &b);
    let mut ours = Replica { buffer: open_at_end(&a, &block), doc: a, rebuilt: false };
    let mut theirs = Replica { buffer: open_at_end(&b, &block), doc: b, rebuilt: false };
    for step in steps.iter().chain([&Step::Sync]) {
        match step {
            Step::Ours(stroke) => ours.apply(stroke)?,
            Step::Theirs(stroke) => theirs.apply(stroke)?,
            Step::Sync => {
                sync(&ours.doc, &theirs.doc);
                ours.refresh()?;
                theirs.refresh()?;
            }
        }
    }
    prop_assert_eq!(ours.doc.tree(), theirs.doc.tree());
    Ok((ours.doc, block))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Two people type Markdown, markers included, into one block and sync
    /// at random moments. Both end with the same document, and each buffer
    /// agrees with its document after every step.
    #[test]
    fn two_replicas_typing_markdown_converge(
        start in "[ab *_`\\[\\]~é]{0,8}",
        steps in arb_steps("[ab *_`\\[\\]()~\\\\é]{0,3}", 2),
    ) {
        run(&steps, &start)?;
    }

    /// Plain typing never loses a character to a concurrent edit.
    #[test]
    fn concurrent_plain_typing_keeps_every_character(
        start in "[a-z ]{0,8}",
        steps in arb_steps("[a-z]{0,3}", 0),
    ) {
        let typed: usize = steps.iter().map(|step| match step {
            Step::Ours(stroke) | Step::Theirs(stroke) => stroke.text.len(),
            Step::Sync => 0,
        }).sum();
        let (a, block) = run(&steps, &start)?;
        prop_assert_eq!(a.inline(&block).unwrap().plain_text().len(), start.len() + typed);
    }
}
