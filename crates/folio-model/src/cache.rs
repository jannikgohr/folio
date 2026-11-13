//! The stored state and the repaired tree as plain values, kept up to date
//! change by change.
//!
//! Building the tree from scratch reads every block, which a large note
//! cannot afford after each key. So a change to a block's text is written
//! into the tree, and a change to the structure moves the nodes it
//! concerns. That second step is only taken while the tree mirrors the
//! stored state one to one: every block listed once, by a parent that
//! accepts it. After a merge that left anything else behind, and whenever
//! a step meets a case it does not cover, the tree is built from scratch
//! again. The repair function stays the one definition of what the tree
//! is, and the tests hold this module to it.

use std::sync::Arc;

use crate::schema::{Children, Schema};
use crate::tree::{BlockId, IdMap, IdSet, Node, RawBlock, RawDoc, Tree, repair, shown_text};

#[derive(Default)]
pub(crate) struct Cache {
    pub loaded: bool,
    pub raw: RawDoc,
    tree: Option<Arc<Tree>>,
    /// The tree shows the stored state as it is, without any repair.
    mirror: bool,
    /// What a view has not been told yet.
    log: Changes,
}

/// What changed in a document since a view last asked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Counts every change to anything but the text of a block: blocks
    /// that came, went or moved, kinds and attributes. A view that sees a
    /// new number reads the tree again.
    pub shape: u64,
    /// The blocks whose text changed and nothing else.
    pub texts: Vec<BlockId>,
}

/// The new state of one block, or `None` once it is gone.
pub(crate) type Change = (BlockId, Option<RawBlock>);

impl Cache {
    pub fn load(&mut self, raw: RawDoc) {
        self.raw = raw;
        self.loaded = true;
        self.tree = None;
        self.log.shape += 1;
    }

    /// Hand out the changes since the last call.
    pub fn take_changes(&mut self) -> Changes {
        Changes { shape: self.log.shape, texts: std::mem::take(&mut self.log.texts) }
    }

    pub fn tree(&mut self, schema: &Schema) -> Arc<Tree> {
        if self.tree.is_none() {
            let tree = repair(&self.raw, schema);
            self.mirror = mirrors(&self.raw, &tree);
            self.tree = Some(Arc::new(tree));
        }
        self.tree.clone().expect("the tree was just built")
    }

    /// Take in a batch of changes: blocks that are new, different or gone,
    /// and the root's child list if it changed.
    pub fn update(&mut self, changes: Vec<Change>, root: Option<Vec<BlockId>>, schema: &Schema) {
        let mut structural: Vec<BlockId> = Vec::new();
        let mut fresh = IdSet::default();
        let mut gone = IdSet::default();
        for (id, new) in changes {
            let old = match &new {
                Some(block) => self.raw.blocks.insert(id.clone(), block.clone()),
                None => self.raw.blocks.remove(&id),
            };
            match (old, new) {
                (None, None) => {}
                (None, Some(_)) => {
                    fresh.insert(id);
                }
                (Some(_), None) => {
                    gone.insert(id);
                }
                (Some(old), Some(new)) if old.kind == new.kind && old.children == new.children => {
                    // Text or attributes only: write them into the tree.
                    if old.attrs != new.attrs {
                        self.log.shape += 1;
                    } else if self.log.texts.len() < 4096 {
                        self.log.texts.push(id.clone());
                    } else {
                        // Nobody is listening. Start over.
                        self.log.texts.clear();
                        self.log.shape += 1;
                    }
                    if let Some(tree) = &mut self.tree
                        && let Some(node) = Arc::make_mut(tree).find_mut(&id)
                    {
                        node.text = shown_text(&new, schema.spec(&new.kind).text);
                        node.attrs = new.attrs;
                    }
                }
                (Some(_), Some(_)) => structural.push(id),
            }
        }
        let root_changed = root.as_ref().is_some_and(|root| root != &self.raw.root);
        if let Some(root) = root {
            self.raw.root = root;
        }
        if structural.is_empty() && fresh.is_empty() && gone.is_empty() && !root_changed {
            return;
        }
        self.log.shape += 1;
        let Some(tree) = self.tree.as_mut().filter(|_| self.mirror) else {
            self.tree = None;
            return;
        };
        let step = Restructure {
            raw: &self.raw,
            schema,
            fresh: &fresh,
            pool: IdMap::default(),
            built: IdSet::default(),
        };
        if !step.run(Arc::make_mut(tree), &structural, root_changed, &gone) {
            self.tree = None;
        }
    }
}

/// Whether the tree shows the stored state as it is: the same children in
/// the same order under every block, and nothing moved by repair.
fn mirrors(raw: &RawDoc, tree: &Tree) -> bool {
    fn same(ids: &[BlockId], nodes: &[Node], raw: &RawDoc) -> bool {
        ids.len() == nodes.len()
            && ids.iter().zip(nodes).all(|(id, node)| {
                id == &node.id
                    && !node.hoisted
                    && !node.misplaced
                    && raw.blocks.get(id).is_some_and(|block| same(&block.children, &node.children, raw))
            })
    }
    same(&raw.root, &tree.blocks, raw)
}

/// One structural step on a tree that mirrors the stored state.
struct Restructure<'a> {
    raw: &'a RawDoc,
    schema: &'a Schema,
    /// Blocks that did not exist before this batch.
    fresh: &'a IdSet,
    /// Nodes taken out of a parent whose child list changed, until the
    /// parent that lists them now takes them in.
    pool: IdMap<Node>,
    /// The new blocks that have a node already.
    built: IdSet,
}

impl Restructure<'_> {
    /// Returns `false` when the tree has to be built from scratch instead.
    fn run(mut self, tree: &mut Tree, structural: &[BlockId], root_changed: bool, gone: &IdSet) -> bool {
        let (raw, schema) = (self.raw, self.schema);
        // Take out the children that changed places, parent by parent.
        // What stands at the start and the end of a list stays where it is.
        let mut kept: Vec<(Option<BlockId>, usize, usize)> = Vec::new();
        if root_changed {
            let (front, back, moved) = split(&mut tree.blocks, &raw.root);
            self.pool.extend(moved.into_iter().map(|node| (node.id.clone(), node)));
            kept.push((None, front, back));
        }
        for id in structural {
            let Some(block) = raw.blocks.get(id) else { return false };
            // The block may already wait in the pool, alone or below
            // another block, when its parent's list changed as well.
            let Some(node) = locate(tree, &mut self.pool, id) else {
                // Not shown at all: a block no parent lists. Its children
                // are not shown either, so a change to them shows nothing.
                continue;
            };
            let (front, back, moved) = split(&mut node.children, &block.children);
            self.pool.extend(moved.into_iter().map(|node| (node.id.clone(), node)));
            kept.push((Some(id.clone()), front, back));
        }

        // Fill each list again, from the pool or with new blocks.
        for (parent, front, back) in kept {
            let (ids, rule) = match &parent {
                None => (&raw.root, schema.root().clone()),
                Some(id) => {
                    let Some(block) = raw.blocks.get(id) else { return false };
                    (&block.children, schema.spec(&block.kind).children.clone())
                }
            };
            let middle = &ids[front..ids.len() - back];
            let Some(nodes) = self.take(middle, &rule) else { return false };
            let children = match &parent {
                None => Some(&mut tree.blocks),
                // The parent may itself wait in the pool for its new place.
                Some(id) => locate(tree, &mut self.pool, id).map(|node| &mut node.children),
            };
            let Some(children) = children else { return false };
            children.splice(front..front, nodes);
        }

        // A block that changed its kind stays where it is if its parent
        // and its children still go with it.
        for id in structural {
            let Some(block) = raw.blocks.get(id) else { return false };
            let Some(rule) = parent_rule(tree, id, self.schema) else { continue };
            let Some(node) = tree.find_mut(id) else { continue };
            let spec = schema.spec(&block.kind);
            let fits = schema.accepts(&rule, &block.kind)
                && node.children.iter().all(|child| schema.accepts(&spec.children, &child.kind));
            if !fits {
                return false;
            }
            node.kind = block.kind.clone();
            node.unknown_kind = !schema.is_known(&block.kind);
            node.text = shown_text(block, spec.text);
            node.attrs = block.attrs.clone();
        }

        // What is left in the pool has no parent any more. A block that is
        // gone must not be in the tree either.
        gone.is_empty() || tree.iter().all(|node| !gone.contains(&node.id))
    }

    /// The nodes for a stretch of a child list: from the pool when the
    /// block was shown before, built when it is new.
    fn take(&mut self, ids: &[BlockId], rule: &Children) -> Option<Vec<Node>> {
        let mut nodes = Vec::with_capacity(ids.len());
        for id in ids {
            let node = match self.pool.remove(id) {
                Some(node) => node,
                // Not new and not in the pool: some other parent lists it
                // as well, or nobody did until now. Repair decides those.
                None if !self.fresh.contains(id) => return None,
                // Listed a second time. Repair shows a block once.
                None if !self.built.insert(id.clone()) => return None,
                None => self.build(id)?,
            };
            if !self.schema.accepts(rule, &node.kind) {
                return None;
            }
            nodes.push(node);
        }
        Some(nodes)
    }

    /// The node of a new block, with everything below it.
    fn build(&mut self, id: &BlockId) -> Option<Node> {
        let block = self.raw.blocks.get(id)?;
        let spec = self.schema.spec(&block.kind);
        let children = self.take(&block.children, &spec.children)?;
        Some(Node {
            id: id.clone(),
            kind: block.kind.clone(),
            attrs: block.attrs.clone(),
            text: shown_text(block, spec.text),
            children,
            unknown_kind: !self.schema.is_known(&block.kind),
            hoisted: false,
            misplaced: false,
        })
    }
}

/// The rule for the children of the parent of `id`, or `None` when the
/// block is not in the tree.
fn parent_rule(tree: &Tree, id: &BlockId, schema: &Schema) -> Option<Children> {
    fn within(nodes: &[Node], rule: &Children, id: &BlockId, schema: &Schema) -> Option<Children> {
        for node in nodes {
            if &node.id == id {
                return Some(rule.clone());
            }
            if let Some(found) = within(&node.children, &schema.spec(&node.kind).children, id, schema) {
                return Some(found);
            }
        }
        None
    }
    within(&tree.blocks, schema.root(), id, schema)
}

/// Take the nodes of `children` that are not at the same place in `ids`
/// out of the list. Returns how many stay at the front and at the back,
/// and the nodes taken out.
fn split(children: &mut Vec<Node>, ids: &[BlockId]) -> (usize, usize, Vec<Node>) {
    let front = children.iter().zip(ids).take_while(|(node, id)| &node.id == *id).count();
    let most = children.len().min(ids.len()) - front;
    let back = children
        .iter()
        .rev()
        .zip(ids.iter().rev())
        .take(most)
        .take_while(|(node, id)| &node.id == *id)
        .count();
    let end = children.len() - back;
    (front, back, children.drain(front..end).collect())
}

fn find_in<'a>(nodes: impl Iterator<Item = &'a mut Node>, id: &BlockId) -> Option<&'a mut Node> {
    for node in nodes {
        if &node.id == id {
            return Some(node);
        }
        if let Some(found) = find_in(node.children.iter_mut(), id) {
            return Some(found);
        }
    }
    None
}

/// A node in the tree or in the pool, at any depth.
fn locate<'a>(tree: &'a mut Tree, pool: &'a mut IdMap<Node>, id: &BlockId) -> Option<&'a mut Node> {
    if tree.find(id).is_some() {
        return tree.find_mut(id);
    }
    find_in(pool.values_mut(), id)
}
