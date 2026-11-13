//! Editing scenarios as text: a Markdown document with the selection
//! written into it.
//!
//! `|` is the head of the selection and `«` its anchor. A lone `|` is a
//! caret. `a «b|` selects `b` forwards, `a |b«` backwards. A test loads a
//! scenario, sends keys to the editor and compares [`show`] with the
//! scenario it expects.
//!
//! In a document with a table the pipe is taken, so the head is `‸`
//! there.

use std::sync::Arc;

use folio_markdown::{export, import};
use folio_model::{
    Affinity, Block, BlockId, Doc, Inline, Marks, Node, Origin, Parent, Position, Schema, Unit, UnitKind,
};

use crate::editor::{Editor, Selection};

const HEAD: char = '|';
/// The head in a document with a table, where a pipe parts the cells.
const TABLE_HEAD: char = '‸';
const ANCHOR: char = '«';

/// Take a marker out of a block's text. Returns where it stood.
fn take(text: &mut Inline, marker: char) -> Option<(u32, Affinity)> {
    let units = text.units();
    let index = units.iter().position(|unit| unit.kind == UnitKind::Char(marker))?;
    let offset = units[..index].iter().map(|unit| unit.kind.len()).sum();
    // The marker was typed inside the marks of the neighbor it belongs to.
    let affinity = match index.checked_sub(1) {
        Some(before) if units[before].marks == units[index].marks => Affinity::Before,
        _ => Affinity::After,
    };
    let mut rest = Inline::new();
    for (at, unit) in units.iter().enumerate() {
        if at != index {
            rest.push_unit(*unit);
        }
    }
    *text = rest;
    Some((offset, affinity))
}

/// Put a marker into a block's text at a position.
fn put(text: &mut Inline, marker: char, position: &Position) {
    let units = text.units();
    let mut index = units.len();
    let mut offset = 0;
    for (at, unit) in units.iter().enumerate() {
        if offset >= position.offset {
            index = at;
            break;
        }
        offset += unit.kind.len();
    }
    let none = Marks::new();
    let before = index.checked_sub(1).map(|at| units[at].marks);
    let after = units.get(index).map(|unit| unit.marks);
    let marks = match position.affinity {
        Affinity::Before => before.or(after),
        Affinity::After => after.or(before),
    }
    .unwrap_or(&none);
    let mut out = Inline::new();
    for (at, unit) in units.iter().enumerate() {
        if at == index {
            out.push_unit(Unit { kind: UnitKind::Char(marker), marks });
        }
        out.push_unit(*unit);
    }
    if index == units.len() {
        out.push_unit(Unit { kind: UnitKind::Char(marker), marks });
    }
    *text = out;
}

/// Open an editor on the document a scenario describes, with its
/// selection. A scenario without a `|` leaves the editor without a caret.
pub fn load(scenario: &str) -> Editor {
    fn strip(
        blocks: &mut [Block],
        path: &mut Vec<usize>,
        found: &mut [Option<(Vec<usize>, u32, Affinity)>; 2],
        head: char,
    ) {
        for (index, block) in blocks.iter_mut().enumerate() {
            path.push(index);
            // The anchor first, so the head's offset does not count it.
            for (slot, marker) in [(1, ANCHOR), (0, head)] {
                if let Some((offset, affinity)) = take(&mut block.text, marker) {
                    found[slot] = Some((path.clone(), offset, affinity));
                }
            }
            strip(&mut block.children, path, found, head);
            path.pop();
        }
    }
    let mut blocks = import(scenario);
    let mut found = [None, None];
    let mark = if scenario.contains(TABLE_HEAD) { TABLE_HEAD } else { HEAD };
    strip(&mut blocks, &mut Vec::new(), &mut found, mark);

    let mut doc = Doc::new(Arc::new(Schema::core()));
    doc.edit(Origin::System, |edit| edit.insert_trees(Parent::Root, 0, &blocks))
        .expect("the scenario is a valid document");
    let tree = doc.tree();
    let locate = |(path, offset, affinity): &(Vec<usize>, u32, Affinity)| {
        let mut nodes = &tree.blocks;
        let mut id: Option<BlockId> = None;
        for index in path {
            id = Some(nodes[*index].id.clone());
            nodes = &nodes[*index].children;
        }
        Position::new(id.expect("a marker is inside a block"), *offset, *affinity)
    };
    let [head, mut anchor] = found;
    // The anchor was taken out while the head was still in the text.
    if let (Some(head), Some(anchor)) = (&head, &mut anchor)
        && head.0 == anchor.0
        && head.1 < anchor.1
    {
        anchor.1 -= mark.len_utf8() as u32;
    }
    let mut editor = Editor::new(doc);
    if let Some(head) = head.as_ref().map(locate) {
        let anchor = anchor.as_ref().map(locate).unwrap_or_else(|| head.clone());
        editor.select(&Selection { anchor, head }).expect("the selection is inside the document");
    }
    editor
}

/// The editor's document and selection as a scenario.
pub fn show(editor: &Editor) -> String {
    fn convert(node: &Node, selection: Option<&Selection>, head: char) -> Block {
        let mut text = node.text.clone();
        if let Some(selection) = selection {
            // The head first, so that it ends up behind an anchor at the
            // same place only when it was put there second.
            if selection.head.block == node.id {
                put(&mut text, head, &selection.head);
            }
            if selection.anchor.block == node.id && !selection.is_caret() {
                let mut anchor = selection.anchor.clone();
                // The head now takes up one character in front of a later
                // anchor.
                if selection.head.block == node.id && selection.head.offset <= anchor.offset {
                    anchor.offset += head.len_utf8() as u32;
                }
                put(&mut text, ANCHOR, &anchor);
            }
        }
        Block {
            kind: node.kind.clone(),
            attrs: node.attrs.clone(),
            text,
            children: node.children.iter().map(|child| convert(child, selection, head)).collect(),
        }
    }
    let selection = editor.selection();
    let tree = editor.doc().tree();
    let has_table = tree.iter().any(|node| node.kind == folio_model::kind::TABLE);
    let head = if has_table { TABLE_HEAD } else { HEAD };
    let blocks: Vec<Block> = tree.blocks.iter().map(|node| convert(node, selection.as_ref(), head)).collect();
    export(&blocks)
}
