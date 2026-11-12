use std::collections::BTreeMap;
use std::sync::Arc;

use folio_model::{
    Affinity, Atom, AttrValue, BlockId, Doc, Inline, MarkValue, Marks, ModelError, NewBlock, Origin, Parent,
    Position, Schema, kind, mark,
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
fn sync(a: &Doc, b: &Doc) {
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
    let doc = doc(1);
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
    let doc = doc(1);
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
    let doc = doc(1);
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
    let (a, b) = (doc(1), doc(2));
    let id =
        a.edit(Origin::Local, |edit| edit.insert_block(Parent::Root, 0, paragraph("**bold* tail")).unwrap());
    sync(&a, &b);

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

    sync(&a, &b);
    assert_eq!(a.inline(&id), b.inline(&id));
    assert_eq!(a.inline(&id).unwrap().plain_text(), "boXld tail!");
}

#[test]
fn concurrent_moves_of_one_block_leave_one_copy() {
    let (a, b) = (doc(1), doc(2));
    let (x, left, right) = a.edit(Origin::Local, |edit| {
        let x = edit.insert_block(Parent::Root, 0, paragraph("x")).unwrap();
        let left = edit.insert_block(Parent::Root, 1, NewBlock::new(kind::QUOTE)).unwrap();
        let right = edit.insert_block(Parent::Root, 2, NewBlock::new(kind::QUOTE)).unwrap();
        (x, left, right)
    });
    sync(&a, &b);

    a.edit(Origin::Local, |edit| edit.move_block(&x, Parent::Block(&left), 0)).unwrap();
    b.edit(Origin::Local, |edit| edit.move_block(&x, Parent::Block(&right), 0)).unwrap();
    sync(&a, &b);

    let tree = a.tree();
    assert_eq!(tree, b.tree());
    assert_eq!(tree.iter().filter(|node| node.id == x).count(), 1);
    assert_eq!(tree.blocks[0].children[0].id, x, "the first place in document order wins");
    assert!(tree.is_valid(a.schema()));
}

#[test]
fn delete_beats_a_concurrent_move_and_text_survives_a_move() {
    let (a, b) = (doc(1), doc(2));
    let (x, y, quote) = a.edit(Origin::Local, |edit| {
        let x = edit.insert_block(Parent::Root, 0, paragraph("x")).unwrap();
        let y = edit.insert_block(Parent::Root, 1, paragraph("y")).unwrap();
        let quote = edit.insert_block(Parent::Root, 2, NewBlock::new(kind::QUOTE)).unwrap();
        (x, y, quote)
    });
    sync(&a, &b);

    a.edit(Origin::Local, |edit| {
        edit.remove_block(&x).unwrap();
        edit.move_block(&y, Parent::Block(&quote), 0).unwrap();
    });
    b.edit(Origin::Local, |edit| {
        edit.move_block(&x, Parent::Block(&quote), 0).unwrap();
        edit.set_inline(&y, &Inline::plain("y edited")).unwrap();
    });
    sync(&a, &b);

    assert_eq!(a.tree(), b.tree());
    assert_eq!(texts(&a), ["", "y edited"]);
}

#[test]
fn sticky_positions_follow_remote_edits() {
    let (a, b) = (doc(1), doc(2));
    let id =
        a.edit(Origin::Local, |edit| edit.insert_block(Parent::Root, 0, paragraph("hello world")).unwrap());
    sync(&a, &b);

    let position = |offset, affinity| Position::new(id.clone(), offset, affinity);
    let before = a.stick(&position(5, Affinity::Before)).unwrap();
    let after = a.stick(&position(5, Affinity::After)).unwrap();
    let end = a.stick(&position(11, Affinity::After)).unwrap();

    b.edit(Origin::Local, |edit| edit.set_inline(&id, &Inline::plain("why, hello, world"))).unwrap();
    sync(&a, &b);

    // "why, " moved everything right by five. The comma landed exactly at
    // the position, where the affinity decides.
    assert_eq!(a.resolve(&before).unwrap().offset, 10);
    assert_eq!(a.resolve(&after).unwrap().offset, 11);
    assert_eq!(a.resolve(&end).unwrap().offset, 17);

    b.edit(Origin::Local, |edit| edit.remove_block(&id)).unwrap();
    sync(&a, &b);
    assert_eq!(a.resolve(&before), None);
}

#[test]
fn updates_that_are_not_updates_are_rejected() {
    assert!(matches!(doc(1).apply_update(&[0xff, 0xff, 0xff]), Err(ModelError::InvalidUpdate(_))));
}

fn arb_marks() -> impl Strategy<Value = Marks> {
    (any::<bool>(), any::<bool>(), prop::option::of(0..2u8)).prop_map(|(strong, em, href)| {
        let mut marks = Marks::new();
        if strong {
            marks.insert(mark::STRONG.to_owned(), MarkValue::On);
        }
        if em {
            marks.insert(mark::EM.to_owned(), MarkValue::On);
        }
        if let Some(href) = href {
            marks.extend(link(&format!("https://example.com/{href}")));
        }
        marks
    })
}

fn arb_inline() -> impl Strategy<Value = Inline> {
    let piece = prop_oneof![
        4 => "[ab*é👋 ]{1,4}".prop_map(Some),
        1 => Just(None),
    ];
    prop::collection::vec((piece, arb_marks()), 0..6).prop_map(|pieces| {
        let mut inline = Inline::new();
        for (text, marks) in pieces {
            match text {
                Some(text) => inline.push_text(&text, &marks),
                None => inline.push_atom(Atom::new("wikilink").with("target", "n"), &marks),
            }
        }
        inline
    })
}

proptest! {
    #[test]
    fn set_inline_reaches_any_target_from_any_start(start in arb_inline(), target in arb_inline()) {
        let doc = doc(1);
        let id: BlockId = doc.edit(Origin::Local, |edit| {
            edit.insert_block(Parent::Root, 0, NewBlock::new(kind::PARAGRAPH).text(start.clone())).unwrap()
        });
        prop_assert_eq!(doc.inline(&id), Some(start));
        doc.edit(Origin::Local, |edit| edit.set_inline(&id, &target)).unwrap();
        prop_assert_eq!(doc.inline(&id), Some(target));
    }

    #[test]
    fn concurrent_set_inline_converges(
        start in arb_inline(), ours in arb_inline(), theirs in arb_inline(),
    ) {
        let (a, b) = (doc(1), doc(2));
        let id = a.edit(Origin::Local, |edit| {
            edit.insert_block(Parent::Root, 0, NewBlock::new(kind::PARAGRAPH).text(start)).unwrap()
        });
        sync(&a, &b);
        a.edit(Origin::Local, |edit| edit.set_inline(&id, &ours)).unwrap();
        b.edit(Origin::Local, |edit| edit.set_inline(&id, &theirs)).unwrap();
        sync(&a, &b);
        prop_assert_eq!(a.inline(&id), b.inline(&id));
        prop_assert_eq!(a.tree(), b.tree());
    }
}
