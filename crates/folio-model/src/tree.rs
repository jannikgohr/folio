//! The read model: a plain tree built from the raw Yrs state and repaired
//! against the schema.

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
        let mut stack: Vec<&Node> = self.blocks.iter().rev().collect();
        std::iter::from_fn(move || {
            let node = stack.pop()?;
            stack.extend(node.children.iter().rev());
            Some(node)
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
    let mut visited = IdSet::default();
    let (mut blocks, rejected) = build(&raw.root, schema.root(), raw, schema, &mut visited);
    // Nothing above the root can take these, so they stay here, flagged.
    blocks.extend(rejected.into_iter().map(|mut node| {
        node.misplaced = true;
        node
    }));
    Tree { blocks }
}

/// Build the children listed in `ids` for a parent with the given rule.
/// Returns the accepted nodes and, in document order, the nodes that have
/// to move further up.
fn build(
    ids: &[BlockId],
    rule: &Children,
    raw: &RawDoc,
    schema: &Schema,
    visited: &mut IdSet,
) -> (Vec<Node>, Vec<Node>) {
    let mut accepted = Vec::new();
    let mut rejected = Vec::new();
    for id in ids {
        let Some(block) = raw.blocks.get(id) else { continue };
        if !visited.insert(id.clone()) {
            continue;
        }
        let spec = schema.spec(&block.kind);
        let (children, hoisted) = build(&block.children, &spec.children, raw, schema, visited);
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
            rejected.push(node);
            rejected.extend(follow);
        }
    }
    (accepted, rejected)
}
