use std::collections::HashMap;

use folio_model::{Attrs, BlockId, Inline, RawBlock, RawDoc, Schema, kind, repair};

fn id(name: &str) -> BlockId {
    BlockId::new(name)
}

/// Build a raw document from `(id, kind, children)` rows.
fn raw(root: &[&str], rows: &[(&str, &str, &[&str])]) -> RawDoc {
    let blocks: HashMap<BlockId, RawBlock> = rows
        .iter()
        .map(|(name, kind, children)| {
            let block = RawBlock {
                kind: (*kind).to_owned(),
                attrs: Attrs::new(),
                text: Inline::plain(name),
                children: children.iter().map(|child| id(child)).collect(),
            };
            (id(name), block)
        })
        .collect();
    RawDoc { root: root.iter().map(|name| id(name)).collect(), blocks }
}

/// The tree as nested ids, such as `a(b c) d`.
fn outline(raw: &RawDoc) -> String {
    fn walk(nodes: &[folio_model::Node]) -> String {
        nodes
            .iter()
            .map(|node| {
                if node.children.is_empty() {
                    node.id.to_string()
                } else {
                    format!("{}({})", node.id, walk(&node.children))
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
    let schema = Schema::core();
    let tree = repair(raw, &schema);
    assert!(tree.is_valid(&schema), "repair must produce a valid tree");
    walk(&tree.blocks)
}

#[test]
fn a_valid_document_passes_through() {
    let doc = raw(
        &["p", "q"],
        &[
            ("p", kind::PARAGRAPH, &[]),
            ("q", kind::QUOTE, &["i"]),
            ("i", kind::LIST_ITEM, &["j"]),
            ("j", kind::PARAGRAPH, &[]),
        ],
    );
    assert_eq!(outline(&doc), "p q(i(j))");
}

#[test]
fn a_repeated_id_counts_once_at_its_first_place() {
    let doc = raw(
        &["q", "p", "r"],
        &[("q", kind::QUOTE, &["p"]), ("r", kind::QUOTE, &["p"]), ("p", kind::PARAGRAPH, &[])],
    );
    assert_eq!(outline(&doc), "q(p) r");
}

#[test]
fn a_cycle_is_cut() {
    let doc = raw(&["a"], &[("a", kind::QUOTE, &["b"]), ("b", kind::QUOTE, &["a", "b"])]);
    assert_eq!(outline(&doc), "a(b)");
}

#[test]
fn missing_and_unlisted_blocks_are_ignored() {
    let doc = raw(&["a", "ghost"], &[("a", kind::PARAGRAPH, &[]), ("orphan", kind::PARAGRAPH, &[])]);
    assert_eq!(outline(&doc), "a");
}

#[test]
fn children_of_a_leaf_move_up_behind_it() {
    let doc = raw(
        &["q", "z"],
        &[
            ("q", kind::QUOTE, &["p", "y"]),
            ("p", kind::PARAGRAPH, &["c", "d"]),
            ("c", kind::PARAGRAPH, &[]),
            ("d", kind::PARAGRAPH, &[]),
            ("y", kind::PARAGRAPH, &[]),
            ("z", kind::PARAGRAPH, &[]),
        ],
    );
    assert_eq!(outline(&doc), "q(p c d y) z");
    let tree = repair(&doc, &Schema::core());
    assert!(tree.find(&id("c")).unwrap().hoisted);
    assert!(!tree.find(&id("y")).unwrap().hoisted);
}

#[test]
fn a_block_climbs_until_something_accepts_it() {
    // A paragraph inside a table row fits neither the row nor the table.
    let doc = raw(
        &["t", "after"],
        &[
            ("t", kind::TABLE, &["r"]),
            ("r", kind::TABLE_ROW, &["cell", "p"]),
            ("cell", kind::TABLE_CELL, &[]),
            ("p", kind::PARAGRAPH, &[]),
            ("after", kind::PARAGRAPH, &[]),
        ],
    );
    assert_eq!(outline(&doc), "t(r(cell)) p after");
}

#[test]
fn a_block_nothing_accepts_stays_at_the_root_flagged() {
    let doc = raw(&["cell", "p"], &[("cell", kind::TABLE_CELL, &[]), ("p", kind::PARAGRAPH, &[])]);
    assert_eq!(outline(&doc), "p cell");
    assert!(repair(&doc, &Schema::core()).find(&id("cell")).unwrap().misplaced);
}

#[test]
fn an_unknown_kind_is_an_opaque_leaf() {
    let doc = raw(&["x"], &[("x", "kanban", &["p"]), ("p", kind::PARAGRAPH, &[])]);
    assert_eq!(outline(&doc), "x p");
    let tree = repair(&doc, &Schema::core());
    assert!(tree.blocks[0].unknown_kind);
    assert_eq!(tree.blocks[0].kind, "kanban");
}
