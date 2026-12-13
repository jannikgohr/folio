use std::sync::Arc;

use folio_editor::scenario::{load, show};
use folio_editor::{BufferSelection, Editor, EditorError, Refresh};
use folio_markdown::{Syntax, attr, parse_inline};
use folio_model::{
    Affinity, AttrValue, BlockId, Doc, Inline, MarkValue, Marks, NewBlock, Origin, Parent, Position, Schema,
    UnitKind, kind, mark,
};
use proptest::prelude::*;

fn editor(client: u64) -> Editor {
    Editor::new(Doc::with_client_id(Arc::new(Schema::core()), client))
}

fn paragraph(editor: &mut Editor, text: &str) -> BlockId {
    let content = parse_inline(text).content;
    editor.edit(Origin::Local, |edit| {
        edit.insert_block(Parent::Root, u32::MAX, NewBlock::new(kind::PARAGRAPH).text(content)).unwrap()
    })
}

fn focus_end(editor: &mut Editor, block: &BlockId) {
    editor.focus(&Position::new(block.clone(), u32::MAX, Affinity::After)).unwrap();
}

fn sync(a: &mut Editor, b: &mut Editor) {
    let to_b = a.doc().encode_update(Some(&b.doc().state_vector())).unwrap();
    let to_a = b.doc().encode_update(Some(&a.doc().state_vector())).unwrap();
    b.apply_update(&to_b).unwrap();
    a.apply_update(&to_a).unwrap();
}

/// Hand each side the updates the other made since the last call, the way
/// hosts sync once both share updates.
fn deliver(a: &mut Editor, b: &mut Editor) {
    loop {
        let (to_b, to_a) = (a.doc().take_updates(), b.doc().take_updates());
        if to_b.is_empty() && to_a.is_empty() {
            return;
        }
        for update in to_b {
            b.apply_update(&update).unwrap();
        }
        for update in to_a {
            a.apply_update(&update).unwrap();
        }
    }
}

fn text(editor: &Editor) -> &str {
    editor.buffer().expect("a block has the caret").text()
}

fn selection(editor: &Editor) -> BufferSelection {
    editor.buffer().expect("a block has the caret").selection()
}

fn marks(names: &[&str]) -> Marks {
    names.iter().map(|name| ((*name).to_owned(), MarkValue::On)).collect()
}

fn strong(text: &str) -> Inline {
    let mut inline = Inline::new();
    inline.push_text(text, &marks(&[mark::STRONG]));
    inline
}

/// Put a mark on the units `from..to` of a block, the way a toolbar command
/// would.
fn add_mark(editor: &mut Editor, block: &BlockId, from: usize, to: usize, name: &str) {
    let current = editor.doc().inline(block).unwrap();
    let mut target = Inline::new();
    for (index, unit) in current.units().into_iter().enumerate() {
        let mut marks = unit.marks.clone();
        if (from..to).contains(&index) {
            marks.insert(name.to_owned(), MarkValue::On);
        }
        match unit.kind {
            UnitKind::Char(c) => target.push_char(c, &marks),
            UnitKind::Atom(atom) => target.push_atom(atom.clone(), &marks),
        }
    }
    editor.edit(Origin::Local, |edit| edit.set_inline(block, &target)).unwrap();
}

#[test]
fn typing_markers_turns_literal_text_into_a_mark() {
    let mut editor = editor(1);
    let block = paragraph(&mut editor, "");
    focus_end(&mut editor, &block);

    for (typed, stored) in [("*", "*"), ("*", "**"), ("b", "**b"), ("o", "**bo")] {
        editor.insert(typed).unwrap();
        assert_eq!(
            editor.doc().inline(&block),
            Some(Inline::plain(stored)),
            "peers see literal text until it parses"
        );
    }
    editor.insert("**").unwrap();
    assert_eq!(text(&editor), "**bo**");
    assert_eq!(editor.doc().inline(&block), Some(strong("bo")));
    assert_eq!(selection(&editor), BufferSelection::caret(6));

    // Deleting one closing star leaves an emphasis and a literal star.
    editor.backspace().unwrap();
    assert_eq!(text(&editor), "**bo*");
    let mut expected = Inline::plain("*");
    expected.push_text("bo", &marks(&[mark::EM]));
    assert_eq!(editor.doc().inline(&block), Some(expected));
}

#[test]
fn opening_a_block_does_not_change_it() {
    let mut editor = editor(1);
    let block = paragraph(&mut editor, "a **b** `c` [d](u) [[Note]] \\*e*");
    let before = editor.doc().state_vector();
    focus_end(&mut editor, &block);
    assert_eq!(text(&editor), "a **b** `c` [d](u) [[Note]] \\*e*");
    assert_eq!(editor.doc().state_vector(), before);
}

#[test]
fn the_caret_opens_on_the_side_its_affinity_names() {
    let mut editor = editor(1);
    let block = paragraph(&mut editor, "a **b** c");
    let mut open = |offset, affinity| {
        editor.focus(&Position::new(block.clone(), offset, affinity)).unwrap();
        selection(&editor).head
    };
    assert_eq!(open(2, Affinity::Before), 2, "outside the bold");
    assert_eq!(open(2, Affinity::After), 4, "inside the bold");
    assert_eq!(open(3, Affinity::Before), 5);
    assert_eq!(open(3, Affinity::After), 7);
}

/// The kind of the block with the caret and its level, if it has one.
fn heading(editor: &Editor) -> (String, Option<AttrValue>) {
    let block = editor.buffer().expect("a block has the caret").block();
    (editor.doc().kind(block).unwrap(), editor.doc().attr(block, attr::LEVEL))
}

#[test]
fn a_heading_keeps_its_prefix_in_the_buffer() {
    let mut editor = load("## |Title");
    assert_eq!(text(&editor), "## Title");
    assert_eq!(selection(&editor), BufferSelection::caret(3));
    assert_eq!(editor.buffer().unwrap().content_start(), 3);

    // One `#` more raises the level, one less lowers it.
    editor.set_selection(BufferSelection::caret(0)).unwrap();
    editor.insert("#").unwrap();
    assert_eq!(
        (text(&editor), heading(&editor)),
        ("### Title", (kind::HEADING.to_owned(), Some(AttrValue::Int(3))))
    );
    editor.backspace().unwrap();
    editor.set_selection(BufferSelection::caret(2)).unwrap();
    editor.backspace().unwrap();
    assert_eq!(
        (text(&editor), heading(&editor)),
        ("# Title", (kind::HEADING.to_owned(), Some(AttrValue::Int(1))))
    );

    // Without its prefix the heading is a paragraph, and undo brings both
    // back.
    editor.set_selection(BufferSelection { anchor: 0, head: 2 }).unwrap();
    editor.backspace().unwrap();
    assert_eq!((text(&editor), heading(&editor)), ("Title", (kind::PARAGRAPH.to_owned(), None)));
    assert_eq!(show(&editor).trim_end(), "|Title");
    assert!(editor.undo());
    assert_eq!(
        (text(&editor), heading(&editor)),
        ("# Title", (kind::HEADING.to_owned(), Some(AttrValue::Int(1))))
    );

    // Seven are no prefix.
    let mut editor = load("###### |a");
    editor.set_selection(BufferSelection::caret(0)).unwrap();
    editor.insert("#").unwrap();
    assert_eq!(heading(&editor), (kind::PARAGRAPH.to_owned(), None));
    assert_eq!(show(&editor).trim_end(), "#|###### a");
}

#[test]
fn a_letter_typed_and_taken_back_in_front_of_a_prefix_leaves_the_heading() {
    for (scenario, saved) in [("# |a", "# a\n"), ("> # |a", "> # a\n")] {
        let mut editor = load(scenario);
        editor.set_selection(BufferSelection::caret(0)).unwrap();
        editor.insert("x").unwrap();
        assert_eq!((text(&editor), heading(&editor)), ("x# a", (kind::PARAGRAPH.to_owned(), None)));
        editor.backspace().unwrap();
        assert_eq!(
            (text(&editor), heading(&editor)),
            ("# a", (kind::HEADING.to_owned(), Some(AttrValue::Int(1)))),
            "{scenario:?}"
        );
        assert_eq!(markdown(&editor), saved);
    }
}

#[test]
fn a_paragraph_that_reads_like_a_heading_keeps_a_backslash_in_its_buffer() {
    let mut editor = load("|\\# a");
    assert_eq!(text(&editor), "\\# a");
    editor.set_selection(BufferSelection::caret(1)).unwrap();
    editor.backspace().unwrap();
    assert_eq!(heading(&editor), (kind::HEADING.to_owned(), Some(AttrValue::Int(1))));
}

#[test]
fn deleting_an_escaped_character_takes_its_escape_along() {
    let delete = |selection: BufferSelection, forward: bool| delete_in("\\# a", selection, forward);
    assert_eq!(delete(BufferSelection::caret(2), false), " a");
    assert_eq!(delete(BufferSelection::caret(1), true), " a");
    assert_eq!(delete(BufferSelection { anchor: 1, head: 2 }, false), " a");
    assert_eq!(delete(BufferSelection { anchor: 2, head: 1 }, true), " a");
}

#[test]
fn deleting_a_character_reference_takes_all_of_it() {
    let delete = |selection: BufferSelection, forward: bool| delete_in("a&amp;b", selection, forward);
    assert_eq!(delete(BufferSelection::caret(6), false), "ab");
    assert_eq!(delete(BufferSelection::caret(1), true), "ab");
    assert_eq!(delete(BufferSelection { anchor: 1, head: 6 }, false), "ab");
}

/// The text of a paragraph whose buffer reads `buffer` after a deletion.
fn delete_in(buffer: &str, selection: BufferSelection, forward: bool) -> String {
    let mut editor = load("|");
    editor.replace(0..0, buffer).unwrap();
    assert_eq!(text(&editor), buffer);
    editor.set_selection(selection).unwrap();
    match forward {
        true => editor.delete().unwrap(),
        false => editor.backspace().unwrap(),
    }
    let block = editor.buffer().unwrap().block().clone();
    editor.doc().inline(&block).unwrap().plain_text()
}

#[test]
fn a_new_level_from_elsewhere_rebuilds_the_prefix() {
    let mut editor = load("## Ti|tle");
    let block = editor.buffer().unwrap().block().clone();
    editor.edit(Origin::Remote, |edit| edit.set_attr(&block, attr::LEVEL, Some(AttrValue::Int(4)))).unwrap();
    assert_eq!(text(&editor), "#### Title");
    assert_eq!(selection(&editor), BufferSelection::caret(7));
    editor.edit(Origin::Remote, |edit| edit.set_kind(&block, kind::PARAGRAPH)).unwrap();
    assert_eq!(text(&editor), "Title");
    assert_eq!(editor.buffer().unwrap().content_start(), 0);
}

/// The kind of the block with the caret and its info string.
fn code(editor: &Editor) -> (String, Option<AttrValue>) {
    let block = editor.buffer().expect("a block has the caret").block();
    (editor.doc().kind(block).unwrap(), editor.doc().attr(block, attr::INFO))
}

#[test]
fn a_code_block_keeps_its_fences_in_the_buffer() {
    let rust = || (kind::CODE_BLOCK.to_owned(), Some(AttrValue::Str("rust".into())));
    let mut editor = load("```rust\nf|n\n```");
    assert_eq!((text(&editor), selection(&editor)), ("```rust\nfn\n```", BufferSelection::caret(9)));

    // The opening fence names the language. A selection in it has no
    // range in the code but copies what it covers.
    editor.set_selection(BufferSelection { anchor: 3, head: 7 }).unwrap();
    assert_eq!(editor.selected_markdown(), "rust");
    editor.insert("py").unwrap();
    assert_eq!(code(&editor), (kind::CODE_BLOCK.to_owned(), Some(AttrValue::Str("py".into()))));
    assert!(editor.undo());
    assert_eq!((text(&editor), code(&editor)), ("```rust\nfn\n```", rust()));

    // Without its closing fence the block is a paragraph of text, and with
    // the fence back it is code again.
    let end = text(&editor).len();
    editor.set_selection(BufferSelection::caret(end)).unwrap();
    editor.backspace().unwrap();
    assert_eq!((text(&editor), code(&editor)), ("```rust\nfn\n``", (kind::PARAGRAPH.to_owned(), None)));
    editor.insert("`").unwrap();
    assert_eq!((text(&editor), code(&editor)), ("```rust\nfn\n```", rust()));
    // Pasting over a fence replaces it in one step, so it stays whole.
    editor.set_selection(BufferSelection { anchor: end - 3, head: end }).unwrap();
    editor.paste("```").unwrap();
    assert_eq!((text(&editor), code(&editor)), ("```rust\nfn\n```", rust()));
    assert_eq!(markdown(&editor), "```rust\nfn\n```\n");

    // Enter behind the closing fence starts a paragraph below, and in front
    // of the opening fence one above.
    editor.enter().unwrap();
    assert_eq!(show(&editor).trim_end(), "```rust\nfn\n```\n\n|");
    let mut editor = load("$$\nx|\n$$");
    editor.set_selection(BufferSelection::caret(0)).unwrap();
    editor.enter().unwrap();
    assert_eq!(show(&editor).trim_end(), "|\n\n$$\nx\n$$");
}

#[test]
fn typing_needs_a_caret() {
    let mut editor = editor(1);
    let block = paragraph(&mut editor, "text");
    assert_eq!(editor.insert("x"), Err(EditorError::NoFocus));
    focus_end(&mut editor, &block);
    editor.blur();
    assert_eq!(editor.backspace(), Err(EditorError::NoFocus));
}

#[test]
fn a_replica_puts_the_caret_in_the_first_block_it_gets() {
    let mut ours = Editor::open("a", Syntax::standard());
    let mut theirs = editor(2);
    sync(&mut ours, &mut theirs);
    theirs.enter().unwrap();
    assert_eq!(show(&theirs), "<br>\n\n|a\n");
}

#[test]
fn a_remote_change_that_rebuilds_the_caret_block_takes_the_caret_along() {
    for (paste, after) in [("b\n\nc", "<br>\n\n|b\n\nca\n"), ("# T", "#\n\n|Ta\n")] {
        let mut ours = Editor::open("a", Syntax::standard());
        let mut theirs = editor(2);
        sync(&mut ours, &mut theirs);
        let block = theirs.doc().tree().blocks[0].id.clone();
        theirs.focus(&Position::new(block, 0, Affinity::After)).unwrap();
        ours.paste(paste).unwrap();
        sync(&mut ours, &mut theirs);
        theirs.enter().unwrap();
        assert_eq!(show(&theirs), after);
    }
}

#[test]
fn a_note_that_is_only_a_divider_has_the_caret_on_it() {
    let mut editor = Editor::open("---", Syntax::standard());
    assert_eq!(editor.buffer().map(|buffer| buffer.text()), Some("---"));
    editor.enter().unwrap();
    assert_eq!(show(&editor), "---\n\n|\n");
    let mut editor = Editor::open("---", Syntax::standard());
    editor.paste("x").unwrap();
    assert_eq!(show(&editor), "---\n\nx|\n");
}

#[test]
fn a_remote_edit_rebuilds_the_buffer_and_keeps_unparsed_markers() {
    let (mut ours, mut theirs) = (editor(1), editor(2));
    let block = paragraph(&mut ours, "see ");
    sync(&mut ours, &mut theirs);

    focus_end(&mut ours, &block);
    ours.insert("**bol").unwrap();

    theirs.focus(&Position::new(block.clone(), 0, Affinity::After)).unwrap();
    theirs.insert("Now ").unwrap();
    sync(&mut ours, &mut theirs);

    assert_eq!(text(&ours), "Now see **bol");
    assert_eq!(selection(&ours), BufferSelection::caret(13), "the caret stays behind what was typed");
    assert_eq!(text(&theirs), "Now see **bol");
    assert_eq!(selection(&theirs), BufferSelection::caret(4));

    ours.insert("d**").unwrap();
    sync(&mut ours, &mut theirs);
    assert_eq!(text(&theirs), "Now see **bold**");
    assert_eq!(ours.doc().inline(&block), theirs.doc().inline(&block));
}

#[test]
fn a_buffer_nothing_touched_keeps_its_spelling() {
    let (mut ours, mut theirs) = (editor(1), editor(2));
    let block = paragraph(&mut ours, "");
    let other = paragraph(&mut ours, "other");
    sync(&mut ours, &mut theirs);

    focus_end(&mut ours, &block);
    ours.insert("__bold__ and \\_").unwrap();
    theirs.edit(Origin::Local, |edit| edit.set_inline(&other, &Inline::plain("changed"))).unwrap();
    let update = theirs.doc().encode_update(Some(&ours.doc().state_vector())).unwrap();

    assert_eq!(ours.apply_update(&update), Ok(Refresh::Unchanged));
    assert_eq!(text(&ours), "__bold__ and \\_");
}

#[test]
fn a_command_on_the_open_block_reaches_the_buffer_before_the_next_key() {
    let mut editor = editor(1);
    let block = paragraph(&mut editor, "text");
    focus_end(&mut editor, &block);

    add_mark(&mut editor, &block, 0, 2, mark::STRONG);
    assert_eq!(text(&editor), "**te**xt");
    assert_eq!(selection(&editor), BufferSelection::caret(8));
    editor.insert("!").unwrap();
    assert_eq!(text(&editor), "**te**xt!");
}

#[test]
fn a_deleted_block_closes_the_buffer() {
    let (mut ours, mut theirs) = (editor(1), editor(2));
    let block = paragraph(&mut ours, "text");
    sync(&mut ours, &mut theirs);
    focus_end(&mut ours, &block);

    theirs.edit(Origin::Local, |edit| edit.remove_block(&block)).unwrap();
    let update = theirs.doc().encode_update(Some(&ours.doc().state_vector())).unwrap();
    assert_eq!(ours.apply_update(&update), Ok(Refresh::Gone));
    assert!(ours.buffer().is_none());
    assert_eq!(ours.insert("x"), Err(EditorError::NoFocus));
}

/// Two people format overlapping stretches at once. Markdown markers cannot
/// cross, so the buffer spells one mark as a tag, and the next keystroke
/// keeps both.
#[test]
fn marks_that_cross_after_a_merge_survive_the_buffer() {
    let (mut ours, mut theirs) = (editor(1), editor(2));
    let block = paragraph(&mut ours, "abc");
    sync(&mut ours, &mut theirs);

    add_mark(&mut ours, &block, 0, 2, mark::STRONG);
    add_mark(&mut theirs, &block, 1, 3, mark::EM);
    sync(&mut ours, &mut theirs);

    let mut crossed = Inline::new();
    crossed.push_text("a", &marks(&[mark::STRONG]));
    crossed.push_text("b", &marks(&[mark::STRONG, mark::EM]));
    crossed.push_text("c", &marks(&[mark::EM]));
    assert_eq!(ours.doc().inline(&block), Some(crossed.clone()));

    focus_end(&mut ours, &block);
    assert_eq!(text(&ours), "<strong>a*b*</strong>*c*");
    ours.insert("!").unwrap();
    crossed.push_text("!", &Marks::new());
    assert_eq!(ours.doc().inline(&block), Some(crossed));
}

/// They delete the word between `**` and `**`, which leaves a divider's
/// line, while we type `[` in front of it. The `[` lands in the divider,
/// which shows no text.
#[test]
fn text_typed_into_a_line_that_became_a_divider_elsewhere_is_hidden() {
    let (mut ours, mut theirs) = (editor(1), editor(2));
    let block = paragraph(&mut ours, "a");
    sync(&mut ours, &mut theirs);
    focus_end(&mut ours, &block);
    focus_end(&mut theirs, &block);

    add_mark(&mut theirs, &block, 0, 1, mark::STRONG);
    ours.replace(0..0, "[").unwrap();
    assert_eq!(text(&theirs), "**a**");
    theirs.replace(2..3, "").unwrap();
    sync(&mut ours, &mut theirs);

    check(&ours).unwrap();
    check(&theirs).unwrap();
    assert_eq!(ours.doc().tree(), theirs.doc().tree());
}

#[test]
fn ranges_that_split_a_character_are_rejected() {
    let mut editor = editor(1);
    let block = paragraph(&mut editor, "é");
    focus_end(&mut editor, &block);
    assert_eq!(editor.replace(1..2, ""), Err(EditorError::InvalidRange(1..2)));
    assert_eq!(editor.replace(0..9, ""), Err(EditorError::InvalidRange(0..9)));
}

/// One edit: where, how many characters to delete, what to type.
#[derive(Clone, Debug)]
struct Stroke {
    at: prop::sample::Index,
    delete: usize,
    text: String,
}

/// A formatting command on a stretch of the block.
#[derive(Clone, Debug)]
struct Format {
    at: prop::sample::Index,
    len: usize,
    name: &'static str,
}

#[derive(Clone, Copy, Debug)]
enum Who {
    Ours,
    Theirs,
}

#[derive(Clone, Debug)]
enum Step {
    Type(Who, Stroke),
    Format(Who, Format),
    Sync,
}

fn arb_who() -> impl Strategy<Value = Who> {
    prop_oneof![Just(Who::Ours), Just(Who::Theirs)]
}

fn arb_steps(alphabet: &'static str, max_delete: usize, formats: u32) -> impl Strategy<Value = Vec<Step>> {
    let stroke = (any::<prop::sample::Index>(), 0..=max_delete, alphabet)
        .prop_map(|(at, delete, text)| Stroke { at, delete, text });
    let name = prop::sample::select(vec![mark::STRONG, mark::EM, mark::STRIKE, mark::CODE, "note"]);
    let format =
        (any::<prop::sample::Index>(), 1..4usize, name).prop_map(|(at, len, name)| Format { at, len, name });
    let step = prop_oneof![
        6 => (arb_who(), stroke).prop_map(|(who, stroke)| Step::Type(who, stroke)),
        formats => (arb_who(), format).prop_map(|(who, format)| Step::Format(who, format)),
        1 => Just(Step::Sync),
    ];
    prop::collection::vec(step, 0..24)
}

fn apply(editor: &mut Editor, block: &BlockId, step: &Step) {
    match step {
        Step::Type(_, stroke) => {
            let text = text(editor);
            let boundaries: Vec<usize> =
                (0..=text.len()).filter(|offset| text.is_char_boundary(*offset)).collect();
            let start = stroke.at.index(boundaries.len());
            let end = (start + stroke.delete).min(boundaries.len() - 1);
            editor.replace(boundaries[start]..boundaries[end], &stroke.text).unwrap();
        }
        Step::Format(_, format) => {
            let units = editor.doc().inline(block).unwrap().units().len();
            if units > 0 {
                let from = format.at.index(units);
                add_mark(editor, block, from, from + format.len, format.name);
            }
        }
        Step::Sync => unreachable!("a sync takes both editors"),
    }
}

/// The one rule: the document holds exactly what the buffer parses to. It
/// holds after typing, after a command and after a merge. The tree is the
/// document: a merge can leave text in a block that takes none, and the
/// tree hides it.
fn check(editor: &Editor) -> Result<(), TestCaseError> {
    let buffer = editor.buffer().expect("a block has the caret");
    let tree = editor.doc().tree();
    let stored = &tree.find(buffer.block()).unwrap().text;
    // A line such as `***` is a divider, which holds no text.
    let parsed = if buffer.is_divider() { Inline::new() } else { parse_inline(buffer.text()).content };
    prop_assert_eq!(&parsed, stored, "the document holds parse(buffer)");
    let selection = buffer.selection();
    prop_assert!(buffer.text().is_char_boundary(selection.anchor));
    prop_assert!(buffer.text().is_char_boundary(selection.head));
    Ok(())
}

fn run(steps: &[Step], start: &str) -> Result<(Editor, BlockId), TestCaseError> {
    let (mut ours, mut theirs) = (editor(1), editor(2));
    let block = paragraph(&mut ours, start);
    sync(&mut ours, &mut theirs);
    ours.doc().share_updates();
    theirs.doc().share_updates();
    focus_end(&mut ours, &block);
    focus_end(&mut theirs, &block);
    for step in steps.iter().chain([&Step::Sync]) {
        match step {
            Step::Type(Who::Ours, _) | Step::Format(Who::Ours, _) => apply(&mut ours, &block, step),
            Step::Type(Who::Theirs, _) | Step::Format(Who::Theirs, _) => apply(&mut theirs, &block, step),
            Step::Sync => deliver(&mut ours, &mut theirs),
        }
        check(&ours)?;
        check(&theirs)?;
    }
    prop_assert_eq!(ours.doc().tree(), theirs.doc().tree());
    Ok((ours, block))
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: std::env::var_os("PROPTEST_CASES").map_or(400, |_| ProptestConfig::default().cases),
        ..ProptestConfig::default()
    })]

    /// Two people type Markdown, markers and tags included, into one block,
    /// format stretches of it and sync at random moments. Both end with the
    /// same document, and each buffer agrees with its document after every
    /// step.
    #[test]
    fn two_replicas_editing_one_block_converge(
        start in "[ab *_`\\[\\]~é<]{0,8}",
        steps in arb_steps("([ab *_`\\[\\]()~\\\\é<>/]|<em>|</em>){0,3}", 2, 2),
    ) {
        run(&steps, &start)?;
    }

    /// Plain typing never loses a character to a concurrent edit.
    #[test]
    fn concurrent_plain_typing_keeps_every_character(
        start in "[a-z ]{0,8}",
        steps in arb_steps("[a-z]{0,3}", 0, 0),
    ) {
        let typed: usize = steps.iter().map(|step| match step {
            Step::Type(_, stroke) => stroke.text.len(),
            _ => 0,
        }).sum();
        let (editor, block) = run(&steps, &start)?;
        prop_assert_eq!(editor.doc().inline(&block).unwrap().plain_text().len(), start.len() + typed);
    }
}

/// `#name` as a tag: syntax a host adds.
struct Hashtags;

impl folio_editor::InlineSyntax for Hashtags {
    fn starts(&self) -> &str {
        "#"
    }

    fn read(&self, src: &str, at: usize) -> Option<(folio_model::Atom, usize)> {
        let name = &src[at + 1..];
        let len = name.find(|c: char| !c.is_alphanumeric()).unwrap_or(name.len());
        (len > 0).then(|| (folio_model::Atom::new("tag").with("name", &name[..len]), at + 1 + len))
    }

    fn write(&self, atom: &folio_model::Atom) -> Option<String> {
        let name = atom.attrs.get("name").filter(|_| atom.kind == "tag")?;
        Some(format!("#{name}"))
    }
}

/// The editor reads what is typed, pasted and copied with the syntax of
/// its host.
#[test]
fn the_host_chooses_the_inline_syntax() {
    use folio_editor::{Editor, Syntax};
    use folio_model::{Block, Doc, Origin, Parent, Schema, Span, kind};

    let open = |syntax: Syntax| {
        let mut doc = Doc::new(std::sync::Arc::new(Schema::core()));
        doc.edit(Origin::System, |edit| edit.insert_trees(Parent::Root, 0, &[Block::new(kind::PARAGRAPH)]))
            .unwrap();
        let id = doc.tree().blocks[0].id.clone();
        let mut editor = Editor::with_syntax(doc, syntax);
        editor.focus(&Position::new(id.clone(), 0, Affinity::After)).unwrap();
        (editor, id)
    };
    let atoms = |editor: &Editor, id| -> Vec<String> {
        let content = editor.doc().inline(id).unwrap();
        content
            .spans()
            .iter()
            .filter_map(|span| match span {
                Span::Atom { atom, .. } => Some(atom.kind.clone()),
                Span::Text { .. } => None,
            })
            .collect()
    };

    let (mut editor, id) = open(Syntax::standard().with(Hashtags));
    editor.insert("see #rust and [[Note]]").unwrap();
    assert_eq!(atoms(&editor, &id), ["tag", "wikilink"]);
    editor.select_all().unwrap();
    assert_eq!(editor.selected_markdown(), "see #rust and [[Note]]");
    editor.paste("#go").unwrap();
    assert_eq!(atoms(&editor, &id), ["tag"]);

    // Without rules the same keys are text.
    let (mut editor, id) = open(Syntax::core());
    editor.insert("see #rust and [[Note]] @bob").unwrap();
    assert!(atoms(&editor, &id).is_empty());
    assert_eq!(editor.buffer().unwrap().text(), "see #rust and [[Note]] @bob");
}

#[test]
fn a_selection_from_a_divider_takes_the_divider_with_it() {
    for (scenario, after) in [("---\n\n|b", "|b"), ("---\n\nab|c", "|c")] {
        let mut editor = load(scenario);
        let divider = editor.doc().tree().blocks[0].id.clone();
        let head = editor.selection().unwrap().head;
        let anchor = Position::new(divider, 0, Affinity::After);
        editor.select(&folio_editor::Selection { anchor, head }).unwrap();
        editor.backspace().unwrap();
        assert_eq!(show(&editor).trim_end(), after, "{scenario:?}");
        assert!(editor.doc().tree().is_valid(editor.doc().schema()));
    }
}

fn markdown(editor: &Editor) -> String {
    editor.syntax().export(&editor.doc().tree().to_blocks())
}

#[test]
fn a_moved_picture_comes_back_in_one_undo() {
    let mut editor = folio_editor::scenario::load("a ![cat](cat.png) b|\n\nc");
    let image = editor.doc().tree().blocks[0].id.clone();
    let last = editor.doc().tree().blocks[1].id.clone();
    editor
        .select(&folio_editor::Selection {
            anchor: folio_model::Position::new(image.clone(), 2, folio_model::Affinity::After),
            head: folio_model::Position::new(image, 3, folio_model::Affinity::Before),
        })
        .unwrap();
    let target = folio_model::Position::new(last, 1, folio_model::Affinity::After);
    assert!(editor.move_selection_to(&target).unwrap());
    assert_eq!(markdown(&editor), "a  b\n\nc![cat](cat.png)\n");
    assert!(editor.undo());
    assert_eq!(markdown(&editor), "a ![cat](cat.png) b\n\nc\n");
}

#[test]
fn a_divider_edits_its_line_and_pastes_behind_it() {
    let mut editor = load("a\n\n---\n\nb|");
    let divider = editor.doc().tree().blocks[1].id.clone();
    editor.focus(&folio_model::Position::new(divider.clone(), 0, folio_model::Affinity::After)).unwrap();
    assert_eq!(editor.buffer().map(|buffer| buffer.text()), Some("---"));
    editor.paste("y").unwrap();
    assert_eq!(markdown(&editor), "a\n\n---\n\ny\n\nb\n");
    editor.focus(&folio_model::Position::new(divider, 0, folio_model::Affinity::After)).unwrap();
    editor.insert("x").unwrap();
    assert_eq!(markdown(&editor), "a\n\n---x\n\ny\n\nb\n");
    editor.backspace().unwrap();
    assert_eq!(markdown(&editor), "a\n\n---\n\ny\n\nb\n");
    // Text that only looks like the line stays text.
    let mut editor = load("a|\\***");
    editor.enter().unwrap();
    assert_eq!(editor.buffer().map(|buffer| buffer.text()), Some("\\***"));
    assert_eq!(markdown(&editor), "a\n\n\\***\n");
}

#[test]
fn a_move_that_would_lose_its_target_changes_nothing() {
    let mut editor = load("one|\n\ntwo\n\nthree");
    let ids: Vec<_> = editor.doc().tree().blocks.iter().map(|block| block.id.clone()).collect();
    let at = |block: usize, offset| {
        folio_model::Position::new(ids[block].clone(), offset, folio_model::Affinity::After)
    };
    // Across blocks the delete merges the target's block away.
    editor.select(&folio_editor::Selection { anchor: at(0, 1), head: at(2, 2) }).unwrap();
    assert!(!editor.move_selection_to(&at(2, 4)).unwrap());
    assert_eq!(markdown(&editor), "one\n\ntwo\n\nthree\n");
    // A block the delete leaves alone is a target.
    editor.select(&folio_editor::Selection { anchor: at(0, 1), head: at(1, 1) }).unwrap();
    assert!(editor.move_selection_to(&at(2, 5)).unwrap());
    assert_eq!(markdown(&editor), "owo\n\nthreene\n\nt\n");
    assert!(editor.undo());
    // Inside the selection there is nowhere to go.
    editor.select(&folio_editor::Selection { anchor: at(1, 0), head: at(1, 3) }).unwrap();
    assert!(!editor.move_selection_to(&at(1, 1)).unwrap());
    assert_eq!(markdown(&editor), "one\n\ntwo\n\nthree\n");
}

#[test]
fn a_selection_across_a_table_stays_where_it_is() {
    let mut editor = load("a|\n\n| x |\n| - |\n| y |\n\nb\n\nc");
    let tree = editor.doc().tree();
    let (first, last) = (tree.blocks[0].id.clone(), tree.blocks[3].id.clone());
    let paragraph = tree.blocks[2].id.clone();
    let at = |id: &folio_model::BlockId, offset| {
        folio_model::Position::new(id.clone(), offset, folio_model::Affinity::After)
    };
    editor.select(&folio_editor::Selection { anchor: at(&first, 0), head: at(&paragraph, 1) }).unwrap();
    assert!(!editor.move_selection_to(&at(&last, 1)).unwrap());
    assert_eq!(markdown(&editor), "a\n\n| x |\n| --- |\n| y |\n\nb\n\nc\n");
}

#[test]
fn pasted_blocks_leave_the_caret_in_text() {
    let mut editor = load("|");
    editor.paste("```\nc\n```\n\n> q").unwrap();
    editor.insert("x").unwrap();
    assert_eq!(markdown(&editor), "```\nc\n```\n\n> qx\n");
}

#[test]
fn deleting_the_language_of_an_empty_code_block_keeps_the_block() {
    let mut editor = load("```rust\n|\n```");
    let text = editor.buffer().unwrap().text().to_owned();
    let at = text.find("rust").unwrap();
    editor.set_selection(BufferSelection { anchor: at, head: at + 4 }).unwrap();
    editor.backspace().unwrap();
    assert_eq!(markdown(&editor), "```\n```\n");
}

/// Press keys at buffer offsets: a key, or `Err(offset)` to put the caret
/// there. Returns the scenario after each undo or redo.
fn undo_run(start: &str, steps: &[Result<&str, usize>]) -> Vec<String> {
    let mut editor = load(start);
    let mut seen = Vec::new();
    for step in steps {
        match *step {
            Err(offset) => editor.set_selection(BufferSelection::caret(offset)).unwrap(),
            Ok("undo") => seen.push((editor.undo(), show(&editor).trim_end().to_owned())),
            Ok("redo") => seen.push((editor.redo(), show(&editor).trim_end().to_owned())),
            Ok("backspace") => editor.backspace().unwrap(),
            Ok("delete") => editor.delete().unwrap(),
            Ok("tab") => editor.indent().unwrap(),
            Ok("break") => editor.break_undo_group(),
            Ok(text) => editor.insert(text).unwrap(),
        }
    }
    seen.into_iter()
        .map(|(done, scenario)| if done { scenario } else { format!("none {scenario}") })
        .collect()
}

#[test]
fn typing_that_cancels_out_is_no_step_for_undo() {
    let typed = [Ok("y"), Ok("break"), Ok("z"), Err(0), Ok("x"), Ok("delete")];
    let keys = |more: &[Result<&'static str, usize>]| [&typed[..], more].concat();
    assert_eq!(undo_run("x|", &keys(&[Ok("undo")])), ["xy|"]);
    assert_eq!(
        undo_run(
            "x|",
            &keys(&[Ok("undo"), Ok("undo"), Ok("undo"), Ok("redo"), Ok("redo"), Ok("redo"), Ok("undo")])
        ),
        ["xy|", "x|", "none x|", "xy|", "xyz|", "none xyz|", "xy|"]
    );
    assert_eq!(
        undo_run("x|", &[Ok("y"), Err(0), Ok("x"), Ok("delete"), Ok("undo"), Ok("redo")]),
        ["x|", "xy|"]
    );
    // Also when the letter that goes is the one that was there, so Yrs
    // has the group take something back.
    assert_eq!(
        undo_run("x|", &[Ok("y"), Err(0), Ok("x"), Ok("backspace"), Ok("undo"), Ok("redo")]),
        ["x|", "xy|"]
    );
    assert_eq!(
        undo_run("x|", &[Ok("y"), Err(1), Ok("x"), Ok("backspace"), Ok("undo"), Ok("redo")]),
        ["x|", "xy|"]
    );
    let keys = [Ok("backspace"), Ok("break"), Ok(" 👍🏽"), Ok("backspace"), Ok("backspace"), Ok("undo")];
    assert_eq!(undo_run("# a| 👍🏽", &keys), ["# a| 👍🏽"]);
}

#[test]
fn a_key_that_changes_nothing_leaves_undo_alone() {
    let run = |start, key| undo_run(start, &[Ok("b"), Err(0), Ok(key), Ok("undo"), Ok("redo")]);
    assert_eq!(run("|a", "backspace"), ["|a", "b|a"]);
    assert_eq!(run("|a", "tab"), ["|a", "b|a"]);
    let run = |key| undo_run("a|", &[Ok("x"), Err(2), Ok(key), Ok("undo"), Ok("redo")]);
    assert_eq!(run("delete"), ["a|", "ax|"]);
    // Between undos and redos too.
    assert_eq!(
        undo_run("|a", &[Ok("b"), Ok("undo"), Ok("redo"), Err(0), Ok("backspace"), Ok("undo"), Ok("redo")]),
        ["|a", "b|a", "|a", "b|a"]
    );
}

/// Type a letter at the start of a line of the view, the way the web view
/// does, and return the file.
fn type_at_line(editor: &mut Editor, line: usize) -> String {
    use folio_editor::{Projection, Unit};
    editor.blur();
    let mut projection = Projection::new(editor, Unit::Utf16);
    let start = projection.starts()[line];
    projection.select(editor, start, start).unwrap();
    let (_, head) = projection.selection(editor);
    projection.input(editor, head, head, "x", head + 1, head + 1).unwrap();
    assert!(editor.doc().tree().is_valid(editor.doc().schema()));
    markdown(editor)
}

#[test]
fn typing_in_an_empty_quote_writes_a_paragraph_into_it() {
    for (file, line, saved) in [(">", 0, "> x\n"), ("> >", 0, "> > x\n"), ("a\n\n>", 1, "a\n\n> x\n")] {
        let mut editor = Editor::open(file, Syntax::standard());
        assert_eq!(type_at_line(&mut editor, line), saved, "{file:?}");
        // Undo takes the letter and the paragraph back in one step.
        assert!(editor.undo());
        assert_eq!(markdown(&editor), markdown(&Editor::open(file, Syntax::standard())));
        assert!(!editor.undo());
    }
    // A paste goes in as well.
    for (pasted, saved) in [("x", "> x\n"), ("x\n\ny", "> x\n>\n> y\n")] {
        let mut editor = Editor::open(">", Syntax::standard());
        editor.paste(pasted).unwrap();
        assert_eq!(markdown(&editor), saved);
    }
}

#[test]
fn typing_in_an_empty_table_writes_a_cell_into_it() {
    for rows in [0, 1] {
        let mut editor = Editor::open("a", Syntax::standard());
        let table = editor.edit(Origin::Local, |edit| {
            let table = edit.insert_block(Parent::Root, 1, NewBlock::new(kind::TABLE)).unwrap();
            for _ in 0..rows {
                edit.insert_block(Parent::Block(&table), 0, NewBlock::new(kind::TABLE_ROW)).unwrap();
            }
            table
        });
        type_at_line(&mut editor, 1);
        let node = editor.doc().tree().iter().find(|node| node.id == table).cloned().unwrap();
        assert_eq!(node.children[0].children[0].text.plain_text(), "x");
    }
}
