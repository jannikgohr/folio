//! A document that changed somewhere else is taken in with as few
//! changes as possible.

use std::sync::Arc;

use folio_editor::scenario::{load, show};
use folio_editor::{Editor, Syntax, note_syntax, seed_update};
use folio_markdown::{canonical, export, import};
use folio_model::{BlockId, Doc, Schema, UnitKind};
use proptest::prelude::*;

/// The id of the block with this text.
fn id(editor: &folio_editor::Editor, text: &str) -> BlockId {
    let tree = editor.doc().tree();
    tree.iter().find(|node| node.text.plain_text() == text).map(|node| node.id.clone()).unwrap()
}

#[test]
fn blocks_that_stay_keep_their_identity() {
    let mut editor = load("# Title\n\nfirst\n\n- a\n  - b\n- c\n\nla|st");
    let (title, first, a, b, c, last) = (
        id(&editor, "Title"),
        id(&editor, "first"),
        id(&editor, "a"),
        id(&editor, "b"),
        id(&editor, "c"),
        id(&editor, "last"),
    );
    // A paragraph came in, one changed its text, an item went and one
    // came.
    assert!(editor.sync_markdown("# Title\n\nnew\n\nfirst one\n\n- a\n  - b\n  - d\n\nlast\n").unwrap());
    assert_eq!(show(&editor), "# Title\n\nnew\n\nfirst one\n\n- a\n  - b\n  - d\n\nla|st\n");
    assert_eq!(id(&editor, "Title"), title);
    assert_eq!(id(&editor, "first one"), first, "a changed text is the same block");
    assert_eq!((id(&editor, "a"), id(&editor, "b"), id(&editor, "last")), (a, b, last));
    assert!(editor.doc().tree().find(&c).is_none());
    assert!(editor.doc().tree().is_valid(editor.doc().schema()));

    // The same file again changes nothing, and neither does one that
    // only differs in how it is written.
    assert!(!editor.sync_markdown(&show(&editor).replace('|', "")).unwrap());
    assert!(
        !editor.sync_markdown("Title\n=====\n\nnew\n\n\nfirst one\n\n* a\n  * b\n  * d\n\nlast").unwrap()
    );

    // It is not the user's change: undo leaves it alone.
    assert!(!editor.undo());
}

#[test]
fn the_caret_stays_in_its_text() {
    // Text in front of the caret, in its own block.
    let mut editor = load("one two| three");
    assert!(editor.sync_markdown("zero one two three four").unwrap());
    assert_eq!(show(&editor), "zero one two| three four\n");
    // A selection across blocks, with a block put between.
    let mut editor = load("a«b\n\nc|d");
    assert!(editor.sync_markdown("ab\n\nnew\n\ncd").unwrap());
    assert_eq!(show(&editor), "a«b\n\nnew\n\nc|d\n");
    // The block with the caret is gone: the caret goes to the top.
    let mut editor = load("keep\n\n- go|ne");
    assert!(editor.sync_markdown("keep\n\nother").unwrap());
    assert_eq!(show(&editor), "|keep\n\nother\n");
    // A kind that changed in place keeps the caret as well.
    let mut editor = load("a tit|le\n\ntext");
    assert!(editor.sync_markdown("a title!\n\ntext").unwrap());
    assert_eq!(show(&editor), "a tit|le!\n\ntext\n");
    // Everything goes, down to an empty file, which is one empty
    // paragraph as when it opens.
    let mut editor = load("a|\n\nb");
    assert!(editor.sync_markdown("").unwrap());
    assert_eq!(editor.doc().tree().blocks.len(), 1);
    assert_eq!(markdown(&editor), markdown(&Editor::open("", Syntax::standard())));
    assert!(!editor.sync_markdown("").unwrap());
}

#[test]
fn a_user_keeps_typing_after_a_sync() {
    let mut editor = load("one|\n\ntwo");
    editor.insert(" more").unwrap();
    assert!(editor.sync_markdown("zero\n\none more\n\ntwo!").unwrap());
    editor.insert(" text").unwrap();
    assert_eq!(show(&editor), "zero\n\none more text|\n\ntwo!\n");
    // Undo takes back what the user typed, not what came from outside.
    assert!(editor.undo());
    assert!(show(&editor).starts_with("zero\n\none more|"), "{}", show(&editor));
    assert!(show(&editor).ends_with("two!\n"));
}

/// A list too long to compare pair by pair still finds what stayed.
#[test]
fn a_long_document_keeps_what_stayed() {
    let lines: Vec<String> = (0..3000).map(|n| format!("line {n}")).collect();
    let mut editor = load(&format!("|{}", lines.join("\n\n")));
    let (early, middle, late) = (id(&editor, "line 10"), id(&editor, "line 1500"), id(&editor, "line 2990"));
    let mut changed = lines.clone();
    changed[5] = "line five".to_owned();
    changed.insert(700, "a new line".to_owned());
    changed.remove(2200);
    changed[2995] = "nearly the last".to_owned();
    assert!(editor.sync_markdown(&changed.join("\n\n")).unwrap());
    assert_eq!(export(&editor.doc().tree().to_blocks()), export(&import(&changed.join("\n\n"))));
    assert_eq!(
        (id(&editor, "line 10"), id(&editor, "line 1500"), id(&editor, "line 2990")),
        (early, middle, late)
    );
}

/// Nested lists, a table, block attributes, links with titles, marks on
/// marks and atoms: everything that has more than one key in a Yrs map.
const SEEDED: &str = "# Title\n\nSome ***bold italic*** and ~~**struck**~~ text, [a link](https://example.com \"its title\"), \
![alt](img.png \"pic\") and $x^2$.\n\n1. one\n   - [x] done\n   - [ ] open\n     3. deep *[em link](a.md \"t\")*\n2. two\n\n\
| a | b |\n|:--|--:|\n| *c* | `d` |\n\n```rust\nfn main() {}\n```\n\n> quote\n";

/// An empty replica, as a host opens one before it takes in a seed.
fn replica() -> Editor {
    Editor::with_syntax(Doc::new(Arc::new(Schema::core())), Syntax::standard())
}

fn markdown(editor: &Editor) -> String {
    editor.syntax().export(&editor.doc().tree().to_blocks())
}

#[test]
fn a_body_seeds_the_same_bytes_every_time() {
    let seed = seed_update(SEEDED, &Syntax::standard());
    // Yrs keeps marks and map entries in hash maps with a random order per
    // map, so a few rounds would catch any of them.
    for _ in 0..8 {
        assert_eq!(seed_update(SEEDED, &Syntax::standard()), seed);
    }
    assert_ne!(seed_update("other", &Syntax::standard()), seed);
}

#[test]
fn a_replica_seeded_twice_holds_one_copy_of_the_body() {
    let open = Editor::open(SEEDED, Syntax::standard());
    let mut editor = replica();
    editor.apply_update(&seed_update(SEEDED, &Syntax::standard())).unwrap();
    assert_eq!(markdown(&editor), markdown(&open));
    editor.apply_update(&seed_update(SEEDED, &Syntax::standard())).unwrap();
    assert_eq!(markdown(&editor), markdown(&open));
    assert!(editor.doc().tree().is_valid(editor.doc().schema()));
}

#[test]
fn seeds_of_two_bodies_merge_as_two_copies() {
    let (first, second) = ("# A\n\n- x\n- y\n", "# A\n\n- x\n- y\n- z\n");
    let mut editor = replica();
    editor.apply_update(&seed_update(first, &Syntax::standard())).unwrap();
    editor.apply_update(&seed_update(second, &Syntax::standard())).unwrap();
    let markdown = markdown(&editor);
    assert_eq!(markdown.matches("# A").count(), 2, "{markdown}");
    assert!(markdown.contains("- z"), "{markdown}");
    assert!(editor.doc().tree().is_valid(editor.doc().schema()));
}

#[test]
fn a_body_without_mentions_keeps_its_at_names_as_text() {
    let body = "hi @bob and [@ann](mindstream://user/ann)\n";
    let open = Editor::open(body, note_syntax(false));
    let mut editor = Editor::with_syntax(Doc::new(Arc::new(Schema::core())), note_syntax(false));
    editor.apply_update(&seed_update(body, &note_syntax(false))).unwrap();
    for editor in [&open, &editor] {
        assert_eq!(markdown(editor), body);
        let tree = editor.doc().tree();
        let units = tree.iter().flat_map(|node| node.text.units());
        assert!(units.into_iter().all(|unit| matches!(unit.kind, UnitKind::Char(_))));
    }
}

#[test]
fn an_empty_body_seeds_one_empty_paragraph() {
    let mut editor = replica();
    editor.apply_update(&seed_update("", &Syntax::standard())).unwrap();
    assert_eq!(markdown(&editor), markdown(&Editor::open("", Syntax::standard())));
    assert_eq!(editor.doc().tree().blocks.len(), 1);
}

const FILE: &str = "((a|b|c|d|a b|\\*\\*a\\*\\*|# h|- i|  - j|1\\. k|> q|```\nx\n```|---|\\| t \\| u \\|\n\\| - \\| - \\||\\$\\$\nm\n\\$\\$|- \\[ \\] l)\n\n?){0,10}";

proptest! {
    #![proptest_config(ProptestConfig {
        cases: std::env::var_os("PROPTEST_CASES").map_or(400, |_| ProptestConfig::default().cases),
        ..ProptestConfig::default()
    })]

    /// Whatever the document held and whatever the file says now, after
    /// the sync the document holds the file.
    #[test]
    fn any_file_can_follow_any_other(before in FILE, after in FILE, again in FILE) {
        let mut editor = load(&format!("|{before}"));
        for file in [&after, &again, &before] {
            // An empty file is one empty paragraph.
            let target = canonical(&import(if file.is_empty() { "<br>" } else { file }));
            let differs = export(&editor.doc().tree().to_blocks()) != export(&target);
            let changed = editor.sync_markdown(file).unwrap();
            prop_assert!(changed || !differs);
            prop_assert!(editor.doc().tree().is_valid(editor.doc().schema()));
            prop_assert_eq!(canonical(&editor.doc().tree().to_blocks()), target, "{:?}", file);
            // A second time there is nothing left to do.
            prop_assert!(!editor.sync_markdown(file).unwrap());
        }
    }
}
