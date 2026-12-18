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

use std::collections::hash_map::Entry;
use std::sync::Arc;

use crate::schema::{Children, Schema};
use crate::tree::{BlockId, IdMap, IdSet, Node, RawBlock, RawDoc, Tree, repair_with_mirror, shown_text};

#[derive(Default)]
pub(crate) struct Cache {
    pub loaded: bool,
    pub raw: RawDoc,
    tree: Option<Arc<Tree>>,
    /// The tree shows the stored state as it is, without any repair.
    mirror: bool,
    /// When `mirror` is true and `tree` is `Some`, maps each block id in the
    /// tree to `(parent, index_hint)` in its parent's child list (or `None`
    /// for root). `parent` is exact; `index_hint` is verified and healed on
    /// lookup.
    locations: IdMap<(Option<BlockId>, usize)>,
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
        self.mirror = false;
        self.locations.clear();
        self.log.shape += 1;
    }

    /// Hand out the changes since the last call.
    pub fn take_changes(&mut self) -> Changes {
        Changes { shape: self.log.shape, texts: std::mem::take(&mut self.log.texts) }
    }

    pub fn tree(&mut self, schema: &Schema) -> Arc<Tree> {
        if self.tree.is_none() {
            let (tree, mirror, locations) = repair_with_mirror(&self.raw, schema);
            self.mirror = mirror;
            self.locations = locations;
            self.tree = Some(Arc::new(tree));
        }
        self.tree.clone().expect("the tree was just built")
    }

    /// Whether the cached tree mirrors `raw` one-to-one and accounts for every
    /// block in `raw.blocks` (no unlisted orphans).
    pub fn is_complete_mirror(&self) -> bool {
        self.tree.is_some() && self.mirror && self.raw.blocks.len() == self.locations.len()
    }

    /// The parent of `id` in the mirrored tree (`None` means root), or `None`
    /// if the tree is not mirrored or `id` is not in it.
    pub fn parent_of(&self, id: &BlockId) -> Option<&Option<BlockId>> {
        if !self.mirror || self.tree.is_none() {
            return None;
        }
        self.locations.get(id).map(|(parent, _)| parent)
    }

    /// Find a node in `tree` using the location hints when mirrored.
    pub fn find_in_tree<'a>(&self, tree: &'a Tree, id: &BlockId) -> Option<&'a Node> {
        if self.mirror && self.tree.is_some() {
            find_with_hints(tree, &self.locations, id)
        } else {
            tree.find(id)
        }
    }

    /// Whether `id` sits below `ancestor` in the mirrored tree. Returns `None`
    /// when the tree is not mirrored so the caller can fall back to walking it.
    pub fn is_descendant(&self, id: &BlockId, ancestor: &BlockId) -> Option<bool> {
        if !self.mirror || self.tree.is_none() {
            return None;
        }
        let mut cur = id;
        while let Some((Some(parent), _)) = self.locations.get(cur) {
            if parent == ancestor {
                return Some(true);
            }
            cur = parent;
        }
        Some(false)
    }

    /// Verify that `locations` agrees with `tree` when mirrored. Used by tests.
    pub fn locations_are_valid(&self) -> bool {
        let Some(tree) = &self.tree else {
            return !self.mirror && self.locations.is_empty();
        };
        if !self.mirror {
            return self.locations.is_empty();
        }
        fn check(
            nodes: &[Node],
            parent: Option<&BlockId>,
            locations: &IdMap<(Option<BlockId>, usize)>,
            count: &mut usize,
        ) -> bool {
            for node in nodes {
                *count += 1;
                if !locations.get(&node.id).is_some_and(|(p, _)| p.as_ref() == parent) {
                    return false;
                }
                if !check(&node.children, Some(&node.id), locations, count) {
                    return false;
                }
            }
            true
        }
        let mut count = 0;
        check(&tree.blocks, None, &self.locations, &mut count) && count == self.locations.len()
    }

    /// Take in a batch of changes: blocks that are new, different or gone,
    /// and the root's child list if it changed.
    pub fn update(&mut self, changes: Vec<Change>, root: Option<Vec<BlockId>>, schema: &Schema) {
        if self.raw.blocks.len() < changes.len() {
            self.raw.blocks.reserve(changes.len() - self.raw.blocks.len());
        }
        if self.tree.is_none() {
            let mut any_structural = false;
            for (id, new) in changes {
                match new {
                    Some(new_block) => match self.raw.blocks.entry(id) {
                        Entry::Vacant(slot) => {
                            slot.insert(new_block);
                            any_structural = true;
                        }
                        Entry::Occupied(mut slot) => {
                            let old = slot.insert(new_block);
                            let cur = slot.get();
                            if old.kind == cur.kind && old.children == cur.children {
                                if old.attrs != cur.attrs {
                                    self.log.shape += 1;
                                } else if self.log.texts.len() < 4096 {
                                    self.log.texts.push(slot.key().clone());
                                } else {
                                    self.log.texts.clear();
                                    self.log.shape += 1;
                                }
                            } else {
                                any_structural = true;
                            }
                        }
                    },
                    None => {
                        if self.raw.blocks.remove(&id).is_some() {
                            any_structural = true;
                        }
                    }
                }
            }
            let root_changed = root.as_ref().is_some_and(|root| root != &self.raw.root);
            if let Some(root) = root {
                self.raw.root = root;
            }
            if any_structural || root_changed {
                self.log.shape += 1;
            }
            return;
        }

        let mut structural: Vec<BlockId> = Vec::new();
        let mut fresh = IdSet::default();
        let mut gone = IdSet::default();
        let mut any_structural = false;
        for (id, new) in changes {
            match new {
                Some(new_block) => match self.raw.blocks.entry(id) {
                    Entry::Vacant(slot) => {
                        if self.mirror {
                            fresh.insert(slot.key().clone());
                        }
                        any_structural = true;
                        slot.insert(new_block);
                    }
                    Entry::Occupied(mut slot) => {
                        let old = slot.insert(new_block);
                        let cur = slot.get();
                        if old.kind == cur.kind && old.children == cur.children {
                            // Text or attributes only: write them into the tree.
                            let attrs_changed = old.attrs != cur.attrs;
                            if attrs_changed {
                                self.log.shape += 1;
                            } else if self.log.texts.len() < 4096 {
                                self.log.texts.push(slot.key().clone());
                            } else {
                                // Nobody is listening. Start over.
                                self.log.texts.clear();
                                self.log.shape += 1;
                            }
                            if let Some(tree) = &mut self.tree
                                && (!self.mirror || self.locations.contains_key(slot.key()))
                            {
                                let tree_mut = Arc::make_mut(tree);
                                let node = if self.mirror {
                                    find_mut_with_hints(tree_mut, &mut self.locations, slot.key())
                                } else {
                                    tree_mut.find_mut(slot.key())
                                };
                                if let Some(node) = node {
                                    node.text = shown_text(cur, schema.spec(&cur.kind).text);
                                    if attrs_changed {
                                        node.attrs = cur.attrs.clone();
                                    }
                                }
                            }
                        } else {
                            any_structural = true;
                            if self.mirror {
                                structural.push(slot.key().clone());
                            }
                        }
                    }
                },
                None => {
                    if self.raw.blocks.remove(&id).is_some() {
                        any_structural = true;
                        if self.mirror {
                            gone.insert(id);
                        }
                    }
                }
            }
        }
        let root_changed = root.as_ref().is_some_and(|root| root != &self.raw.root);
        if let Some(root) = root {
            self.raw.root = root;
        }
        if !any_structural && !root_changed {
            return;
        }
        self.log.shape += 1;
        let Some(tree) = self.tree.as_mut().filter(|_| self.mirror) else {
            self.tree = None;
            self.mirror = false;
            self.locations.clear();
            return;
        };
        let step = Restructure {
            raw: &self.raw,
            schema,
            fresh: &fresh,
            pool: IdMap::default(),
            built: IdSet::default(),
            locations: &mut self.locations,
        };
        if !step.run(Arc::make_mut(tree), &structural, root_changed, &gone) {
            self.tree = None;
            self.mirror = false;
            self.locations.clear();
        }
    }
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
    /// Parent and index hints kept in sync with the tree.
    locations: &'a mut IdMap<(Option<BlockId>, usize)>,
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
            let Some(node) = locate(tree, &mut self.pool, self.locations, id) else {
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
                Some(id) => locate(tree, &mut self.pool, self.locations, id).map(|node| &mut node.children),
            };
            let Some(children) = children else { return false };
            for (offset, node) in nodes.iter().enumerate() {
                self.locations.insert(node.id.clone(), (parent.clone(), front + offset));
            }
            children.splice(front..front, nodes);
        }

        // What is left in the pool has no parent any more; drop its subtrees
        // from the location map so `locations` holds exactly the tree's nodes.
        for node in self.pool.values() {
            remove_subtree_locations(node, self.locations);
        }

        // A block that changed its kind stays where it is if its parent
        // and its children still go with it.
        for id in structural {
            let Some(block) = raw.blocks.get(id) else { return false };
            let Some((parent, _)) = self.locations.get(id) else { continue };
            let rule = match parent {
                None => schema.root(),
                Some(parent_id) => {
                    let Some(parent_block) = raw.blocks.get(parent_id) else { return false };
                    &schema.spec(&parent_block.kind).children
                }
            };
            let spec = schema.spec(&block.kind);
            if !schema.accepts(rule, &block.kind) {
                return false;
            }
            let Some(node) = find_mut_with_hints(tree, self.locations, id) else { return false };
            if !node.children.iter().all(|child| schema.accepts(&spec.children, &child.kind)) {
                return false;
            }
            node.kind = block.kind.clone();
            node.unknown_kind = !schema.is_known(&block.kind);
            node.text = shown_text(block, spec.text);
            node.attrs = block.attrs.clone();
        }

        // A block that is gone must not be in the tree either.
        gone.iter().all(|id| !self.locations.contains_key(id))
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
        for (idx, child) in children.iter().enumerate() {
            self.locations.insert(child.id.clone(), (Some(id.clone()), idx));
        }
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

fn remove_subtree_locations(node: &Node, locations: &mut IdMap<(Option<BlockId>, usize)>) {
    locations.remove(&node.id);
    for child in &node.children {
        remove_subtree_locations(child, locations);
    }
}

/// Find `id` in `children`, checking `hint` first and probing outward.
fn find_index(children: &[Node], hint: usize, id: &BlockId) -> Option<usize> {
    let len = children.len();
    if len == 0 {
        return None;
    }
    let start = hint.min(len - 1);
    if &children[start].id == id {
        return Some(start);
    }
    let max_dist = start.max(len - 1 - start);
    for d in 1..=max_dist {
        let right = start + d;
        if right < len && &children[right].id == id {
            return Some(right);
        }
        if let Some(left) = start.checked_sub(d)
            && &children[left].id == id
        {
            return Some(left);
        }
    }
    None
}

fn find_with_hints<'a>(
    tree: &'a Tree,
    locations: &IdMap<(Option<BlockId>, usize)>,
    id: &BlockId,
) -> Option<&'a Node> {
    let (parent, hint) = locations.get(id)?;
    if parent.is_none() {
        let idx = find_index(&tree.blocks, *hint, id)?;
        return Some(&tree.blocks[idx]);
    }
    let mut chain: Vec<(&BlockId, usize)> = Vec::with_capacity(4);
    let mut cur = id;
    while let Some((p, h)) = locations.get(cur) {
        chain.push((cur, *h));
        match p {
            None => break,
            Some(next) => {
                if chain.iter().any(|(seen, _)| *seen == next) {
                    return None;
                }
                cur = next;
            }
        }
    }
    if locations.get(chain.last()?.0)?.0.is_some() {
        return None;
    }
    let mut iter = chain.into_iter().rev();
    let (first_id, first_hint) = iter.next()?;
    let first_idx = find_index(&tree.blocks, first_hint, first_id)?;
    let mut node = &tree.blocks[first_idx];
    for (child_id, child_hint) in iter {
        let idx = find_index(&node.children, child_hint, child_id)?;
        node = &node.children[idx];
    }
    Some(node)
}

fn find_mut_with_hints<'a>(
    tree: &'a mut Tree,
    locations: &mut IdMap<(Option<BlockId>, usize)>,
    id: &BlockId,
) -> Option<&'a mut Node> {
    let (parent, hint) = locations.get(id)?;
    if parent.is_none() {
        let idx = find_index(&tree.blocks, *hint, id)?;
        if idx != *hint {
            locations.get_mut(id).expect("present").1 = idx;
        }
        return Some(&mut tree.blocks[idx]);
    }
    let mut chain: Vec<(BlockId, usize)> = Vec::with_capacity(4);
    let mut cur = id;
    while let Some((p, h)) = locations.get(cur) {
        chain.push((cur.clone(), *h));
        match p {
            None => break,
            Some(next) => {
                if chain.iter().any(|(seen, _)| seen == next) {
                    return None;
                }
                cur = next;
            }
        }
    }
    if locations.get(&chain.last()?.0)?.0.is_some() {
        return None;
    }
    let mut iter = chain.into_iter().rev();
    let (first_id, first_hint) = iter.next()?;
    let first_idx = find_index(&tree.blocks, first_hint, &first_id)?;
    if first_idx != first_hint
        && let Some(entry) = locations.get_mut(&first_id)
    {
        entry.1 = first_idx;
    }
    let mut node = &mut tree.blocks[first_idx];
    for (child_id, child_hint) in iter {
        let idx = find_index(&node.children, child_hint, &child_id)?;
        if idx != child_hint
            && let Some(entry) = locations.get_mut(&child_id)
        {
            entry.1 = idx;
        }
        node = &mut node.children[idx];
    }
    Some(node)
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

/// A node in the tree or in the pool, at any depth.
fn locate<'a>(
    tree: &'a mut Tree,
    pool: &'a mut IdMap<Node>,
    locations: &mut IdMap<(Option<BlockId>, usize)>,
    id: &BlockId,
) -> Option<&'a mut Node> {
    if pool.contains_key(id) {
        return pool.get_mut(id);
    }
    let (parent, hint) = locations.get(id)?;
    if parent.is_none() {
        let idx = find_index(&tree.blocks, *hint, id)?;
        if idx != *hint {
            locations.get_mut(id).expect("present").1 = idx;
        }
        return Some(&mut tree.blocks[idx]);
    }
    let mut chain: Vec<(BlockId, usize)> = Vec::with_capacity(4);
    let mut cur = id;
    let mut pool_root: Option<BlockId> = None;
    while let Some((p, h)) = locations.get(cur) {
        chain.push((cur.clone(), *h));
        match p {
            None => break,
            Some(next) => {
                if pool.contains_key(next) {
                    pool_root = Some(next.clone());
                    break;
                }
                if chain.iter().any(|(seen, _)| seen == next) {
                    return None;
                }
                cur = next;
            }
        }
    }
    if pool_root.is_none() && locations.get(&chain.last()?.0)?.0.is_some() {
        return None;
    }
    let mut iter = chain.into_iter().rev();
    let mut node = match pool_root {
        Some(root_id) => pool.get_mut(&root_id)?,
        None => {
            let (first_id, first_hint) = iter.next()?;
            let first_idx = find_index(&tree.blocks, first_hint, &first_id)?;
            if first_idx != first_hint
                && let Some(entry) = locations.get_mut(&first_id)
            {
                entry.1 = first_idx;
            }
            &mut tree.blocks[first_idx]
        }
    };
    for (child_id, child_hint) in iter {
        let idx = find_index(&node.children, child_hint, &child_id)?;
        if idx != child_hint
            && let Some(entry) = locations.get_mut(&child_id)
        {
            entry.1 = idx;
        }
        node = &mut node.children[idx];
    }
    Some(node)
}
