//! The tree a document keeps up to date step by step must equal the tree
//! built from scratch, after every kind of change.

use std::sync::Arc;

use folio_model::{BlockId, Doc, Inline, NewBlock, Origin, Parent, Schema, Tree, kind, repair};
use proptest::prelude::*;

#[derive(Clone, Debug)]
enum Op {
    Insert { parent: Option<usize>, index: u32, kind: &'static str },
    Remove(usize),
    Move { block: usize, parent: Option<usize>, index: u32 },
    SetKind(usize, &'static str),
    SetText(usize, String),
    Undo,
    Redo,
    Sync,
}

fn arb_kind() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec![
        kind::PARAGRAPH,
        kind::LIST_ITEM,
        kind::QUOTE,
        kind::HEADING,
        kind::DIVIDER,
        "mystery",
    ])
}

fn arb_op() -> impl Strategy<Value = Op> {
    let parent = || prop::option::of(0..8usize);
    prop_oneof![
        4 => (parent(), 0..4u32, arb_kind()).prop_map(|(parent, index, kind)| Op::Insert { parent, index, kind }),
        2 => (0..8usize).prop_map(Op::Remove),
        4 => (0..8usize, parent(), 0..4u32).prop_map(|(block, parent, index)| Op::Move { block, parent, index }),
        2 => (0..8usize, arb_kind()).prop_map(|(block, kind)| Op::SetKind(block, kind)),
        2 => (0..8usize, "[a-c]{0,3}").prop_map(|(block, text)| Op::SetText(block, text)),
        1 => Just(Op::Undo),
        1 => Just(Op::Redo),
        2 => Just(Op::Sync),
    ]
}

fn outline(tree: &Tree) -> String {
    fn walk(nodes: &[folio_model::Node], out: &mut String) {
        for node in nodes {
            out.push_str(&format!("{}:{}", node.kind.get(..2).unwrap_or(&node.kind), node.text.plain_text()));
            if node.hoisted || node.misplaced {
                out.push('!');
            }
            if !node.children.is_empty() {
                out.push('(');
                walk(&node.children, out);
                out.push(')');
            }
            out.push(' ');
        }
    }
    let mut out = String::new();
    walk(&tree.blocks, &mut out);
    out
}

/// Apply an operation. `made` lists every block made so far, on either
/// replica, so that a number picks the same block on every run.
fn apply(doc: &mut Doc, op: &Op, made: &mut Vec<BlockId>) {
    let known = made.clone();
    let pick = |index: usize| known.get(index % known.len().max(1)).filter(|id| doc.contains(id)).cloned();
    match op {
        Op::Insert { parent, index, kind } => {
            let parent = parent.and_then(pick);
            let parent = parent.as_ref().map_or(Parent::Root, Parent::Block);
            if let Ok(id) =
                doc.edit(Origin::Local, |edit| edit.insert_block(parent, *index, NewBlock::new(*kind)))
            {
                made.push(id);
            }
        }
        Op::Remove(block) => {
            if let Some(id) = pick(*block) {
                let _ = doc.edit(Origin::Local, |edit| edit.remove_block(&id));
            }
        }
        Op::Move { block, parent, index } => {
            if let Some(id) = pick(*block) {
                let parent = parent.and_then(pick);
                let parent = parent.as_ref().map_or(Parent::Root, Parent::Block);
                // A move into the block's own subtree is refused.
                let _ = doc.edit(Origin::Local, |edit| edit.move_block(&id, parent, *index));
            }
        }
        Op::SetKind(block, kind) => {
            if let Some(id) = pick(*block) {
                let _ = doc.edit(Origin::Local, |edit| edit.set_kind(&id, kind));
            }
        }
        Op::SetText(block, text) => {
            if let Some(id) = pick(*block) {
                let _ = doc.edit(Origin::Local, |edit| edit.set_inline(&id, &Inline::plain(text)));
            }
        }
        Op::Undo => drop(doc.undo()),
        Op::Redo => drop(doc.redo()),
        Op::Sync => {}
    }
    doc.close_undo_group();
}

fn sync(a: &mut Doc, b: &mut Doc) {
    let to_b = a.encode_update(Some(&b.state_vector())).unwrap();
    let to_a = b.encode_update(Some(&a.state_vector())).unwrap();
    b.apply_update(&to_b).unwrap();
    a.apply_update(&to_a).unwrap();
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(600))]

    #[test]
    fn the_kept_tree_equals_a_tree_built_from_scratch(ops in prop::collection::vec((any::<bool>(), arb_op()), 0..40)) {
        let schema = Arc::new(Schema::core());
        let (mut a, mut b) = (Doc::with_client_id(schema.clone(), 1), Doc::with_client_id(schema, 2));
        let mut made = Vec::new();
        for (first, op) in ops {
            match op {
                Op::Sync => sync(&mut a, &mut b),
                op => apply(if first { &mut a } else { &mut b }, &op, &mut made),
            }
            for doc in [&a, &b] {
                // Reading the tree here is what keeps it up to date step by
                // step, the way a view reads it after every change.
                let kept = doc.tree();
                let built = repair(&doc.raw(), doc.schema());
                prop_assert_eq!(outline(&kept), outline(&built));
                prop_assert!(doc.cache_is_current());
            }
        }
        sync(&mut a, &mut b);
        prop_assert_eq!(a.tree(), b.tree());
    }
}
