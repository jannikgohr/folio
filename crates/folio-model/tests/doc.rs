use std::collections::BTreeMap;
use std::sync::Arc;

use folio_model::{
    Affinity, Atom, AttrValue, BlockId, Doc, Inline, MarkValue, Marks, ModelError, NewBlock, Origin, Parent,
    Position, Schema, StickyPosition, kind, mark,
};
use proptest::prelude::*;

fn doc(client: u64) -> Doc {
    Doc::with_client_id(Arc::new(Schema::core()), client)
}

fn paragraph(text: &str) -> NewBlock {
    NewBlock::new(kind::PARAGRAPH).text(Inline::plain(text))
}

fn marks(names: &[&str]) -> Marks {
    names.iter().map(|name| ((*name).to_owned(), MarkValue::On)).collect()
}

fn link(href: &str) -> Marks {
    let attrs = BTreeMap::from([("href".to_owned(), href.to_owned())]);
    Marks::from([(mark::LINK.to_owned(), MarkValue::Attrs(attrs))])
}

/// Send everything each side is missing to the other.
fn sync(a: &mut Doc, b: &mut Doc) {
    let to_b = a.encode_update(Some(&b.state_vector())).unwrap();
    let to_a = b.encode_update(Some(&a.state_vector())).unwrap();
    b.apply_update(&to_b).unwrap();
    a.apply_update(&to_a).unwrap();
}

fn texts(doc: &Doc) -> Vec<String> {
    doc.tree().iter().map(|node| node.text.plain_text()).collect()
}

#[test]
fn blocks_insert_move_and_remove() {
    let mut doc = doc(1);
    let (a, b, c) = doc.edit(Origin::Local, |edit| {
        let a = edit.insert_block(Parent::Root, 0, paragraph("a")).unwrap();
        let b = edit
            .insert_block(Parent::Root, 1, NewBlock::new(kind::LIST_ITEM).text(Inline::plain("b")))
            .unwrap();
        let c = edit.insert_block(Parent::Block(&b), 0, paragraph("c")).unwrap();
        (a, b, c)
    });
    assert_eq!(texts(&doc), ["a", "b", "c"]);
    assert_eq!(doc.tree().blocks[1].children[0].id, c);

    doc.edit(Origin::Local, |edit| edit.move_block(&a, Parent::Block(&b), 1)).unwrap();
    assert_eq!(texts(&doc), ["b", "c", "a"]);

    let cycle = doc.edit(Origin::Local, |edit| edit.move_block(&b, Parent::Block(&c), 0));
    assert_eq!(cycle, Err(ModelError::Cycle(b.clone())));

    doc.edit(Origin::Local, |edit| edit.remove_block(&b)).unwrap();
    assert!(doc.tree().blocks.is_empty());
    assert!(!doc.contains(&c), "children go with their parent");
}

#[test]
fn attributes_and_kind_change_in_place() {
    let mut doc = doc(1);
    let id = doc.edit(Origin::Local, |edit| {
        edit.insert_block(
            Parent::Root,
            0,
            NewBlock::new(kind::HEADING).attr("level", 2).text(Inline::plain("Title")),
        )
        .unwrap()
    });
    let tree = doc.tree();
    assert_eq!(tree.blocks[0].attrs.get("level"), Some(&AttrValue::Int(2)));

    doc.edit(Origin::Local, |edit| {
        edit.set_kind(&id, kind::PARAGRAPH).unwrap();
        edit.set_attr(&id, "level", None).unwrap();
    });
    let tree = doc.tree();
    assert_eq!(tree.blocks[0].kind, kind::PARAGRAPH);
    assert!(tree.blocks[0].attrs.is_empty());
    assert_eq!(tree.blocks[0].text.plain_text(), "Title");
}

#[test]
fn inline_content_round_trips_through_yrs() {
    let mut doc = doc(1);
    let mut content = Inline::new();
    content.push_text("plain ", &Marks::new());
    content.push_text("bold ", &marks(&[mark::STRONG]));
    content.push_text("both", &marks(&[mark::STRONG, mark::EM]));
    content.push_atom(Atom::new("wikilink").with("target", "Note"), &Marks::new());
    content.push_text(" grüße 👋 ", &Marks::new());
    content.push_text("site", &link("https://example.com"));

    let id = doc.edit(Origin::Local, |edit| {
        edit.insert_block(Parent::Root, 0, NewBlock::new(kind::PARAGRAPH).text(content.clone())).unwrap()
    });
    assert_eq!(doc.inline(&id), Some(content));
}

#[test]
fn set_inline_keeps_untouched_text_mergeable() {
    let (mut a, mut b) = (doc(1), doc(2));
    let id =
        a.edit(Origin::Local, |edit| edit.insert_block(Parent::Root, 0, paragraph("**bold* tail")).unwrap());
    sync(&mut a, &mut b);

    // A closes the marker, which removes three asterisks and formats "bold".
    let mut target = Inline::new();
    target.push_text("bold", &marks(&[mark::STRONG]));
    target.push_text(" tail", &Marks::new());
    a.edit(Origin::Local, |edit| edit.set_inline(&id, &target)).unwrap();

    // B meanwhile types inside the word and at the end.
    let mut theirs = Inline::plain("**boXld* tail!");
    b.edit(Origin::Local, |edit| edit.set_inline(&id, &theirs)).unwrap();
    theirs = b.inline(&id).unwrap();
    assert_eq!(theirs.plain_text(), "**boXld* tail!");

    sync(&mut a, &mut b);
    assert_eq!(a.inline(&id), b.inline(&id));
    assert_eq!(a.inline(&id).unwrap().plain_text(), "boXld tail!");
}

/// The case that `Text::apply_delta` gets wrong in Yrs 0.28: a deletion
/// next to the start of a link, followed by an insert. The insert must not
/// pick up the link.
#[test]
fn an_insert_behind_a_deletion_gets_its_own_marks() {
    let mut doc = doc(1);
    let mut start = Inline::plain(" é");
    start.push_text("👋👋", &link("https://example.com/0"));
    let id = doc.edit(Origin::Local, |edit| {
        edit.insert_block(Parent::Root, 0, NewBlock::new(kind::PARAGRAPH).text(start)).unwrap()
    });
    let target = Inline::plain("👋é");
    doc.edit(Origin::Local, |edit| edit.set_inline(&id, &target)).unwrap();
    assert_eq!(doc.inline(&id), Some(target));
}

#[test]
fn content_a_document_cannot_hold_is_refused() {
    let mut doc = doc(1);
    let id = doc.edit(Origin::Local, |edit| edit.insert_block(Parent::Root, 0, paragraph("a")).unwrap());
    let cases = [
        {
            let mut inline = Inline::new();
            inline.push_text("a", &marks(&["not a name"]));
            inline
        },
        {
            let mut inline = Inline::new();
            let empty = MarkValue::Attrs(BTreeMap::new());
            inline.push_text("a", &Marks::from([(mark::LINK.to_owned(), empty)]));
            inline
        },
        {
            let mut inline = Inline::new();
            inline.push_atom(Atom::new("wikilink").with("no key", "x"), &Marks::new());
            inline
        },
    ];
    for content in cases {
        assert!(!content.is_valid());
        let result = doc.edit(Origin::Local, |edit| edit.set_inline(&id, &content));
        assert_eq!(result, Err(ModelError::InvalidContent));
    }
    assert_eq!(doc.inline(&id), Some(Inline::plain("a")));
}

#[test]
fn concurrent_moves_of_one_block_leave_one_copy() {
    let (mut a, mut b) = (doc(1), doc(2));
    let (x, left, right) = a.edit(Origin::Local, |edit| {
        let x = edit.insert_block(Parent::Root, 0, paragraph("x")).unwrap();
        let left = edit.insert_block(Parent::Root, 1, NewBlock::new(kind::QUOTE)).unwrap();
        let right = edit.insert_block(Parent::Root, 2, NewBlock::new(kind::QUOTE)).unwrap();
        (x, left, right)
    });
    sync(&mut a, &mut b);

    a.edit(Origin::Local, |edit| edit.move_block(&x, Parent::Block(&left), 0)).unwrap();
    b.edit(Origin::Local, |edit| edit.move_block(&x, Parent::Block(&right), 0)).unwrap();
    sync(&mut a, &mut b);

    let tree = a.tree();
    assert_eq!(tree, b.tree());
    assert_eq!(tree.iter().filter(|node| node.id == x).count(), 1);
    assert_eq!(tree.blocks[0].children[0].id, x, "the first place in document order wins");
    assert!(tree.is_valid(a.schema()));
}

#[test]
fn delete_beats_a_concurrent_move_and_text_survives_a_move() {
    let (mut a, mut b) = (doc(1), doc(2));
    let (x, y, quote) = a.edit(Origin::Local, |edit| {
        let x = edit.insert_block(Parent::Root, 0, paragraph("x")).unwrap();
        let y = edit.insert_block(Parent::Root, 1, paragraph("y")).unwrap();
        let quote = edit.insert_block(Parent::Root, 2, NewBlock::new(kind::QUOTE)).unwrap();
        (x, y, quote)
    });
    sync(&mut a, &mut b);

    a.edit(Origin::Local, |edit| {
        edit.remove_block(&x).unwrap();
        edit.move_block(&y, Parent::Block(&quote), 0).unwrap();
    });
    b.edit(Origin::Local, |edit| {
        edit.move_block(&x, Parent::Block(&quote), 0).unwrap();
        edit.set_inline(&y, &Inline::plain("y edited")).unwrap();
    });
    sync(&mut a, &mut b);

    assert_eq!(a.tree(), b.tree());
    assert_eq!(texts(&a), ["", "y edited"]);
}

/// Two replicas move one block into different parents. Both parents then
/// list it, and the tree shows it under the first. Deleting the other
/// parent must not take the block with it.
#[test]
fn deleting_a_parent_spares_a_block_the_tree_shows_elsewhere() {
    let (mut a, mut b) = (doc(1), doc(2));
    let item = |text: &str| NewBlock::new(kind::LIST_ITEM).text(Inline::plain(text));
    let (first, second, moved) = a.edit(Origin::Local, |edit| {
        let first = edit.insert_block(Parent::Root, 0, item("first")).unwrap();
        let second = edit.insert_block(Parent::Root, 1, item("second")).unwrap();
        let moved = edit.insert_block(Parent::Root, 2, item("moved")).unwrap();
        (first, second, moved)
    });
    sync(&mut a, &mut b);
    a.edit(Origin::Local, |edit| edit.move_block(&moved, Parent::Block(&first), 0)).unwrap();
    b.edit(Origin::Local, |edit| edit.move_block(&moved, Parent::Block(&second), 0)).unwrap();
    sync(&mut a, &mut b);
    assert_eq!(a.tree().find(&first).unwrap().children[0].id, moved);

    a.edit(Origin::Local, |edit| edit.remove_block(&second)).unwrap();
    sync(&mut a, &mut b);
    for doc in [&a, &b] {
        assert_eq!(texts(doc), ["first", "moved"]);
    }
    // Deleting the parent that shows it does delete it.
    a.edit(Origin::Local, |edit| edit.remove_block(&first)).unwrap();
    assert!(!a.contains(&moved));
}

#[test]
fn undo_takes_back_local_changes_only() {
    let (mut a, mut b) = (doc(1), doc(2));
    let id = a.edit(Origin::Local, |edit| edit.insert_block(Parent::Root, 0, paragraph("a")).unwrap());
    a.close_undo_group();
    sync(&mut a, &mut b);
    b.edit(Origin::Local, |edit| edit.insert_block(Parent::Root, 1, paragraph("theirs"))).unwrap();
    sync(&mut a, &mut b);
    a.edit(Origin::Local, |edit| edit.set_inline(&id, &Inline::plain("ab"))).unwrap();
    a.edit(Origin::Local, |edit| edit.remove_block(&id)).unwrap();
    assert_eq!(texts(&a), ["theirs"]);

    // One group holds both changes, and undo brings the block back whole.
    assert_eq!(a.undo_depth(), (2, 0));
    assert!(a.undo());
    assert_eq!(texts(&a), ["a", "theirs"]);
    assert!(a.redo());
    assert_eq!(texts(&a), ["theirs"]);
    assert!(a.undo());
    assert!(a.undo());
    assert_eq!(texts(&a), ["theirs"], "the other replica's block stays");
    assert!(!a.undo());
}

#[test]
fn undo_brings_back_a_removed_attribute_that_was_set_and_taken_back_since() {
    let mut a = doc(1);
    let level = |value: i64| Some(AttrValue::Int(value));
    let id = a.edit(Origin::Local, |edit| {
        edit.insert_block(Parent::Root, 0, NewBlock::new(kind::HEADING).attr("level", 2i64)).unwrap()
    });
    a.close_undo_group();
    let step = |a: &mut Doc, value: Option<AttrValue>| {
        a.edit(Origin::Local, |edit| edit.set_attr(&id, "level", value)).unwrap();
        a.close_undo_group();
    };
    step(&mut a, None);
    step(&mut a, level(1));
    assert!(a.undo());
    // A new change empties the redo stack, which knew of the one taken back.
    step(&mut a, level(3));
    assert!(a.undo());
    assert_eq!(a.attr(&id, "level"), None);
    assert!(a.undo());
    assert_eq!(a.attr(&id, "level"), level(2));
}

#[test]
fn sticky_positions_follow_remote_edits() {
    let (mut a, mut b) = (doc(1), doc(2));
    let id =
        a.edit(Origin::Local, |edit| edit.insert_block(Parent::Root, 0, paragraph("hello world")).unwrap());
    sync(&mut a, &mut b);

    let position = |offset, affinity| Position::new(id.clone(), offset, affinity);
    let before = a.stick(&position(5, Affinity::Before)).unwrap();
    let after = a.stick(&position(5, Affinity::After)).unwrap();
    let end = a.stick(&position(11, Affinity::After)).unwrap();

    b.edit(Origin::Local, |edit| edit.set_inline(&id, &Inline::plain("why, hello, world"))).unwrap();
    sync(&mut a, &mut b);

    // "why, " moved everything right by five. The comma landed exactly at
    // the position, where the affinity decides.
    assert_eq!(a.resolve(&before).unwrap().offset, 10);
    assert_eq!(a.resolve(&after).unwrap().offset, 11);
    assert_eq!(a.resolve(&end).unwrap().offset, 17);

    // Sent as bytes, a position means the same on the other replica.
    let sent = StickyPosition::decode(&after.encode()).unwrap();
    assert_eq!(b.resolve(&sent).unwrap().offset, 11);
    assert_eq!(StickyPosition::decode(&[1, 0]), None);

    b.edit(Origin::Local, |edit| edit.remove_block(&id)).unwrap();
    sync(&mut a, &mut b);
    assert_eq!(a.resolve(&before), None);
}

#[test]
fn an_insert_keeps_marks_that_rely_on_formatting_a_remote_delete_left_behind() {
    let (mut a, mut b) = (doc(1), doc(2));
    let mut start = Inline::plain("x");
    start.push_text("aaa", &marks(&[mark::STRONG]));
    start.push_text("y", &Marks::new());
    let id = a.edit(Origin::Local, |edit| {
        edit.insert_block(Parent::Root, 0, NewBlock::new(kind::PARAGRAPH).text(start)).unwrap()
    });
    sync(&mut a, &mut b);
    a.share_updates();
    b.share_updates();

    let mut bold = Inline::new();
    bold.push_text("a", &marks(&[mark::STRONG]));
    a.edit(Origin::Local, |edit| edit.set_inline(&id, &Inline::new())).unwrap();
    a.edit(Origin::Local, |edit| edit.set_inline(&id, &bold)).unwrap();
    for update in a.take_updates() {
        b.apply_update(&update).unwrap();
    }
    for update in b.take_updates() {
        a.apply_update(&update).unwrap();
    }

    assert_eq!(a.inline(&id), Some(bold.clone()));
    assert_eq!(b.inline(&id), Some(bold));
}

#[test]
fn all_updates_come_one_per_side_and_a_deletion_is_one() {
    let (mut a, mut b) = (doc(1), doc(2));
    a.share_updates();
    b.share_updates();
    let id = a.edit(Origin::Local, |edit| edit.insert_block(Parent::Root, 0, paragraph("one two"))).unwrap();
    a.edit(Origin::System, |edit| edit.insert_block(Parent::Root, 1, paragraph("three"))).unwrap();
    let [(update, false)] = &a.take_all_updates()[..] else { panic!("one local update") };
    b.apply_update(update).unwrap();
    assert_eq!(texts(&b), ["one two", "three"]);
    assert!(matches!(&b.take_all_updates()[..], [(_, true)]));
    b.apply_update(update).unwrap();
    assert_eq!(b.take_all_updates(), []);

    let vector = a.state_vector();
    a.edit(Origin::Local, |edit| edit.set_inline(&id, &Inline::plain("one"))).unwrap();
    assert_eq!(a.state_vector(), vector);
    let [(update, false)] = &a.take_all_updates()[..] else { panic!("one local update") };
    b.apply_update(update).unwrap();
    assert_eq!(texts(&b), ["one", "three"]);
}

#[test]
fn updates_that_are_not_updates_are_rejected() {
    assert!(matches!(doc(1).apply_update(&[0xff, 0xff, 0xff]), Err(ModelError::InvalidUpdate(_))));
}

fn arb_marks() -> impl Strategy<Value = Marks> {
    let name = prop::sample::select(vec![mark::STRONG, mark::EM, mark::STRIKE, mark::CODE, "note"]);
    (prop::collection::btree_set(name, 0..3), prop::option::of(0..2u8), prop::option::of("[a-b]{0,2}"))
        .prop_map(|(names, href, color)| {
            let mut marks: Marks = names.into_iter().map(|name| (name.to_owned(), MarkValue::On)).collect();
            if let Some(href) = href {
                marks.extend(link(&format!("https://example.com/{href}")));
            }
            if let Some(color) = color {
                let attrs = BTreeMap::from([("color".to_owned(), color)]);
                marks.insert("highlight".to_owned(), MarkValue::Attrs(attrs));
            }
            marks
        })
}

fn arb_inline() -> impl Strategy<Value = Inline> {
    let piece = prop_oneof![
        4 => "[ab*é👋 ]{1,4}".prop_map(Ok),
        1 => "(wikilink|math)".prop_map(|kind| Err(Atom::new(kind).with("target", "n"))),
    ];
    prop::collection::vec((piece, arb_marks()), 0..6).prop_map(|pieces| {
        let mut inline = Inline::new();
        for (piece, marks) in pieces {
            match piece {
                Ok(text) => inline.push_text(&text, &marks),
                Err(atom) => inline.push_atom(atom, &marks),
            }
        }
        inline
    })
}

proptest! {
    #[test]
    fn set_inline_reaches_any_target_from_any_start(start in arb_inline(), target in arb_inline()) {
        let mut doc = doc(1);
        let id: BlockId = doc.edit(Origin::Local, |edit| {
            edit.insert_block(Parent::Root, 0, NewBlock::new(kind::PARAGRAPH).text(start.clone())).unwrap()
        });
        prop_assert_eq!(doc.inline(&id), Some(start));
        doc.edit(Origin::Local, |edit| edit.set_inline(&id, &target)).unwrap();
        prop_assert_eq!(doc.inline(&id), Some(target));
    }

    /// What a document hands out, it also takes back.
    #[test]
    fn stored_content_is_valid(content in arb_inline()) {
        let mut doc = doc(1);
        let id = doc.edit(Origin::Local, |edit| {
            edit.insert_block(Parent::Root, 0, NewBlock::new(kind::PARAGRAPH).text(content)).unwrap()
        });
        prop_assert!(doc.inline(&id).unwrap().is_valid());
    }

    #[test]
    fn concurrent_set_inline_converges(
        start in arb_inline(), ours in arb_inline(), theirs in arb_inline(),
    ) {
        let (mut a, mut b) = (doc(1), doc(2));
        let id = a.edit(Origin::Local, |edit| {
            edit.insert_block(Parent::Root, 0, NewBlock::new(kind::PARAGRAPH).text(start)).unwrap()
        });
        sync(&mut a, &mut b);
        a.edit(Origin::Local, |edit| edit.set_inline(&id, &ours)).unwrap();
        b.edit(Origin::Local, |edit| edit.set_inline(&id, &theirs)).unwrap();
        sync(&mut a, &mut b);
        prop_assert_eq!(a.inline(&id), b.inline(&id));
        prop_assert_eq!(a.tree(), b.tree());
    }
}
