//! The read model: a plain tree built from the raw Yrs state and repaired
//! against the schema.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;

use crate::block::Block;
use crate::inline::Inline;
use crate::schema::{Children, Schema, TextKind};

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockId(Arc<str>);

impl BlockId {
    pub fn new(id: impl Into<Arc<str>>) -> Self {
        BlockId(id.into())
    }

    pub fn random() -> Self {
        BlockId(yrs::uuid_v4())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for BlockId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A hasher for block ids. They are random, so mixing their bytes a little
/// is enough, and the tree is rebuilt often enough for the difference to
/// the default hasher to show.
#[derive(Default)]
pub struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.0 = (self.0.rotate_left(5) ^ u64::from_le_bytes(word)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
}

/// A map keyed by block id.
pub type IdMap<V> = HashMap<BlockId, V, BuildHasherDefault<IdHasher>>;
/// A set of block ids.
pub type IdSet = HashSet<BlockId, BuildHasherDefault<IdHasher>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttrValue {
    Str(String),
    Bool(bool),
    Int(i64),
}

impl From<&str> for AttrValue {
    fn from(value: &str) -> Self {
        AttrValue::Str(value.to_owned())
    }
}

impl From<bool> for AttrValue {
    fn from(value: bool) -> Self {
        AttrValue::Bool(value)
    }
}

impl From<i64> for AttrValue {
    fn from(value: i64) -> Self {
        AttrValue::Int(value)
    }
}

pub type Attrs = BTreeMap<String, AttrValue>;

/// A block as stored, before repair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawBlock {
    pub kind: String,
    pub attrs: Attrs,
    pub text: Inline,
    pub children: Vec<BlockId>,
}

/// The stored state: a flat block map plus the root's child list. It may
/// break the schema in any way concurrent edits can produce.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RawDoc {
    pub root: Vec<BlockId>,
    pub blocks: IdMap<RawBlock>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub id: BlockId,
    pub kind: String,
    pub attrs: Attrs,
    pub text: Inline,
    pub children: Vec<Node>,
    /// The schema does not know this kind. The view shows it as source.
    pub unknown_kind: bool,
    /// Repair moved this block out of a parent that does not accept it.
    pub hoisted: bool,
    /// Nothing accepts this block, not even the root. It stays at the root.
    pub misplaced: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tree {
    pub blocks: Vec<Node>,
}

impl Tree {
    /// All nodes in document order.
    pub fn iter(&self) -> impl Iterator<Item = &Node> {
        let mut stack: Vec<std::slice::Iter<'_, Node>> =
            if self.blocks.is_empty() { Vec::new() } else { vec![self.blocks.iter()] };
        std::iter::from_fn(move || {
            while let Some(top) = stack.last_mut() {
                if let Some(node) = top.next() {
                    if !node.children.is_empty() {
                        stack.push(node.children.iter());
                    }
                    return Some(node);
                }
                stack.pop();
            }
            None
        })
    }

    /// The tree without ids and repair flags.
    pub fn to_blocks(&self) -> Vec<Block> {
        self.blocks.iter().map(Block::from).collect()
    }

    pub fn find(&self, id: &BlockId) -> Option<&Node> {
        self.iter().find(|node| &node.id == id)
    }

    pub(crate) fn find_mut(&mut self, id: &BlockId) -> Option<&mut Node> {
        fn within<'a>(nodes: &'a mut [Node], id: &BlockId) -> Option<&'a mut Node> {
            for node in nodes {
                if &node.id == id {
                    return Some(node);
                }
                if let Some(found) = within(&mut node.children, id) {
                    return Some(found);
                }
            }
            None
        }
        within(&mut self.blocks, id)
    }

    /// Whether every block sits where the schema allows and no id repeats.
    /// Misplaced root blocks are the one tolerated exception.
    pub fn is_valid(&self, schema: &Schema) -> bool {
        fn check(nodes: &[Node], rule: &Children, schema: &Schema, at_root: bool) -> bool {
            nodes.iter().all(|node| {
                let accepted = schema.accepts(rule, &node.kind) || (at_root && node.misplaced);
                accepted && check(&node.children, &schema.spec(&node.kind).children, schema, false)
            })
        }
        let mut seen = HashSet::<&BlockId, BuildHasherDefault<IdHasher>>::default();
        self.iter().all(|node| seen.insert(&node.id)) && check(&self.blocks, schema.root(), schema, true)
    }
}

/// The text a reader sees for a block: none for a kind without text, and
/// no marks for a kind that takes none.
pub(crate) fn shown_text(block: &RawBlock, kind: TextKind) -> Inline {
    match kind {
        TextKind::Rich => block.text.clone(),
        TextKind::Plain => block.text.without_marks(),
        TextKind::None => Inline::new(),
    }
}

/// Build the tree every reader sees. The function is pure, so all peers
/// that hold the same raw state agree on the result.
pub fn repair(raw: &RawDoc, schema: &Schema) -> Tree {
    repair_with_mirror(raw, schema).0
}

/// Build the repaired tree, whether it mirrors `raw` one-to-one without
/// any repair, and (when it does) each node's `(parent, index)` location.
pub(crate) fn repair_with_mirror(
    raw: &RawDoc,
    schema: &Schema,
) -> (Tree, bool, IdMap<(Option<BlockId>, usize)>) {
    let mut locations = IdMap::with_capacity_and_hasher(raw.blocks.len(), Default::default());
    let mut mirror = true;
    let (mut blocks, rejected) =
        build(&raw.root, None, schema.root(), raw, schema, &mut locations, &mut mirror);
    // Nothing above the root can take these, so they stay here, flagged.
    if !rejected.is_empty() {
        mirror = false;
        blocks.extend(rejected.into_iter().map(|mut node| {
            node.misplaced = true;
            node
        }));
    }
    let locations = if mirror { locations } else { IdMap::default() };
    (Tree { blocks }, mirror, locations)
}

/// Build the children listed in `ids` for a parent with the given rule.
/// Returns the accepted nodes and, in document order, the nodes that have
/// to move further up.
fn build(
    ids: &[BlockId],
    parent: Option<&BlockId>,
    rule: &Children,
    raw: &RawDoc,
    schema: &Schema,
    locations: &mut IdMap<(Option<BlockId>, usize)>,
    mirror: &mut bool,
) -> (Vec<Node>, Vec<Node>) {
    let mut accepted = Vec::with_capacity(ids.len());
    let mut rejected = Vec::new();
    for id in ids {
        let Some(block) = raw.blocks.get(id) else {
            *mirror = false;
            continue;
        };
        let slot_index = accepted.len();
        match locations.entry(id.clone()) {
            Entry::Occupied(_) => {
                *mirror = false;
                continue;
            }
            Entry::Vacant(slot) => {
                slot.insert((parent.cloned(), slot_index));
            }
        }
        let spec = schema.spec(&block.kind);
        let (children, hoisted) =
            build(&block.children, Some(id), &spec.children, raw, schema, locations, mirror);
        let text = shown_text(block, spec.text);
        let node = Node {
            id: id.clone(),
            kind: block.kind.clone(),
            attrs: block.attrs.clone(),
            text,
            children,
            unknown_kind: !schema.is_known(&block.kind),
            hoisted: false,
            misplaced: false,
        };
        let follow = hoisted.into_iter().map(|mut node| {
            node.hoisted = true;
            node
        });
        if schema.accepts(rule, &node.kind) {
            accepted.push(node);
            // Hoisted descendants land right after the subtree they left.
            for node in follow {
                if schema.accepts(rule, &node.kind) {
                    accepted.push(node);
                } else {
                    rejected.push(node);
                }
            }
        } else {
            *mirror = false;
            rejected.push(node);
            rejected.extend(follow);
        }
    }
    (accepted, rejected)
}
