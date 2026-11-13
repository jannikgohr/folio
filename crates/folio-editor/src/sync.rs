//! Taking in a document that changed somewhere else, such as a file that
//! another program wrote.
//!
//! The new blocks are compared with the tree and only what differs is
//! written. A block that is the same keeps its identity, so the caret, a
//! selection, findings and what other replicas did to it all stay where
//! they are.

use std::hash::{DefaultHasher, Hash, Hasher};

use folio_model::{Block, Edit, Node, Origin, Parent};

use crate::buffer::EditorError;
use crate::editor::Editor;

/// Past this many pairs of blocks to compare, the blocks of a list are
/// matched by their place alone.
const MAX_PAIRS: usize = 4_000_000;

/// A stretch of blocks longer than this, with nothing in it that stayed,
/// is taken out and put in anew. Changing that many blocks one by one
/// costs more than it keeps.
const MAX_REWRITE: usize = 512;

/// How many blocks ahead an edited block is looked for.
const NEAR: usize = 32;

fn same(node: &Node, block: &Block) -> bool {
    node.kind == block.kind
        && node.attrs == block.attrs
        && node.text == block.text
        && node.children.len() == block.children.len()
        && node.children.iter().zip(&block.children).all(|(node, block)| same(node, block))
}

/// A number that is the same for a node and a block that are the same.
fn print_of(kind: &str, attrs: &folio_model::Attrs, text: &folio_model::Inline, children: &[u64]) -> u64 {
    let mut hasher = DefaultHasher::new();
    kind.hash(&mut hasher);
    format!("{attrs:?}{text:?}").hash(&mut hasher);
    children.hash(&mut hasher);
    hasher.finish()
}

fn node_print(node: &Node) -> u64 {
    let children: Vec<u64> = node.children.iter().map(node_print).collect();
    print_of(&node.kind, &node.attrs, &node.text, &children)
}

fn block_print(block: &Block) -> u64 {
    let children: Vec<u64> = block.children.iter().map(block_print).collect();
    print_of(&block.kind, &block.attrs, &block.text, &children)
}

/// For lists too long to compare pair by pair: the blocks that occur
/// once on each side, as far as they stand in the same order. This is
/// how a patience diff finds its way.
fn landmarks(old: &[u64], new: &[u64]) -> Vec<(usize, usize)> {
    use std::collections::HashMap;
    // Where a number stands, if it stands only once.
    let once = |prints: &[u64]| {
        let mut places: HashMap<u64, Option<usize>> = HashMap::new();
        for (index, print) in prints.iter().enumerate() {
            places.entry(*print).and_modify(|place| *place = None).or_insert(Some(index));
        }
        places
    };
    let in_new = once(new);
    let mut pairs: Vec<(usize, usize)> =
        once(old).into_iter().filter_map(|(print, place)| Some((place?, (*in_new.get(&print)?)?))).collect();
    pairs.sort_unstable();
    // The longest run of pairs that rise on both sides. `ends[n]` is the
    // pair that ends the best run of n + 1 pairs so far.
    let mut ends: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = vec![None; pairs.len()];
    for (index, (_, j)) in pairs.iter().enumerate() {
        let length = ends.partition_point(|end| pairs[*end].1 < *j);
        before[index] = length.checked_sub(1).map(|shorter| ends[shorter]);
        match ends.get_mut(length) {
            Some(end) => *end = index,
            None => ends.push(index),
        }
    }
    let mut run = Vec::with_capacity(ends.len());
    let mut at = ends.last().copied();
    while let Some(index) = at {
        run.push(pairs[index]);
        at = before[index];
    }
    run.reverse();
    run
}

/// The pairs of an old and a new block that stay as they are: a longest
/// run of equal blocks in the same order.
fn kept(old: &[u64], new: &[u64]) -> Vec<(usize, usize)> {
    if old.len().saturating_mul(new.len()) > MAX_PAIRS {
        return landmarks(old, new);
    }
    // lengths[i][j]: the longest run in old[i..] and new[j..].
    let width = new.len() + 1;
    let mut lengths = vec![0u32; (old.len() + 1) * width];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            lengths[i * width + j] = if old[i] == new[j] {
                lengths[(i + 1) * width + j + 1] + 1
            } else {
                lengths[(i + 1) * width + j].max(lengths[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j, mut pairs) = (0, 0, Vec::new());
    while i < old.len() && j < new.len() {
        if old[i] == new[j] {
            pairs.push((i, j));
            (i, j) = (i + 1, j + 1);
        } else if lengths[(i + 1) * width + j] >= lengths[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

/// A number that is the same for blocks of one kind with the same text,
/// whatever else they hold.
fn shallow_print(kind: &str, text: &folio_model::Inline) -> u64 {
    print_of(kind, &folio_model::Attrs::new(), text, &[])
}

/// Whether one text looks like an edit of the other: what they share at
/// the start and at the end is at least half of the shorter one.
fn similar(a: &str, b: &str) -> bool {
    let front = a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count();
    let (rest_a, rest_b) = (a.chars().count() - front, b.chars().count() - front);
    let back =
        a.chars().rev().zip(b.chars().rev()).take(rest_a.min(rest_b)).take_while(|(a, b)| a == b).count();
    let shorter = (front + rest_a).min(front + rest_b);
    shorter > 0 && (front + back) * 2 >= shorter
}

/// Which old block becomes which new one, in rising order. A pair is of
/// one kind. Old blocks without a partner go and new ones come.
fn align(old: &[Node], new: &[Block]) -> Vec<(usize, usize)> {
    // Fill the stretches between the pairs found so far with what a
    // finer look finds there.
    fn refine(
        pairs: Vec<(usize, usize)>,
        ends: (usize, usize),
        mut look: impl FnMut(std::ops::Range<usize>, std::ops::Range<usize>) -> Vec<(usize, usize)>,
    ) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let (mut i, mut j) = (0, 0);
        for (keep_old, keep_new) in pairs.into_iter().chain([ends]) {
            out.extend(look(i..keep_old, j..keep_new));
            if (keep_old, keep_new) != ends {
                out.push((keep_old, keep_new));
            }
            (i, j) = (keep_old + 1, keep_new + 1);
        }
        out
    }
    let ends = (old.len(), new.len());
    // Blocks that are the same, with all that is below them.
    let old_prints: Vec<u64> = old.iter().map(node_print).collect();
    let new_prints: Vec<u64> = new.iter().map(block_print).collect();
    let pairs = kept(&old_prints, &new_prints);
    // Blocks with the same text, whose attributes or children changed.
    let old_prints: Vec<u64> = old.iter().map(|node| shallow_print(&node.kind, &node.text)).collect();
    let new_prints: Vec<u64> = new.iter().map(|block| shallow_print(&block.kind, &block.text)).collect();
    let pairs = refine(pairs, ends, |olds, news| {
        let found = kept(&old_prints[olds.clone()], &new_prints[news.clone()]);
        found.into_iter().map(|(i, j)| (olds.start + i, news.start + j)).collect()
    });
    // Blocks whose text was edited: the next new block of the kind that
    // reads alike.
    let old_texts: Vec<String> = old.iter().map(|node| node.text.plain_text()).collect();
    let new_texts: Vec<String> = new.iter().map(|block| block.text.plain_text()).collect();
    let pairs = refine(pairs, ends, |olds, news| {
        let mut found = Vec::new();
        if olds.len().max(news.len()) > MAX_REWRITE {
            return found;
        }
        let mut from = news.start;
        for i in olds {
            // Not far ahead: an edit moves a block by a few places, and
            // a long stretch of new blocks must not cost its square.
            let alike = (from..news.end.min(from + NEAR))
                .find(|j| old[i].kind == new[*j].kind && similar(&old_texts[i], &new_texts[*j]));
            if let Some(j) = alike {
                found.push((i, j));
                from = j + 1;
            }
        }
        found
    });
    // What is left stands in pairs by its place, where the kinds agree.
    // A paragraph that was written anew is still that paragraph.
    refine(pairs, ends, |olds, news| {
        if olds.len().max(news.len()) > MAX_REWRITE {
            return Vec::new();
        }
        olds.zip(news).filter(|(i, j)| old[*i].kind == new[*j].kind).collect()
    })
}

/// Make the children of `parent`, which are `old`, be `new`.
fn sync_children(
    edit: &mut Edit<'_>,
    parent: Parent<'_>,
    old: &[Node],
    new: &[Block],
) -> Result<(), EditorError> {
    // What stands the same at both ends is left alone.
    let front = old.iter().zip(new).take_while(|(node, block)| same(node, block)).count();
    let most = old.len().min(new.len()) - front;
    let back = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(most)
        .take_while(|(node, block)| same(node, block))
        .count();
    let (old, new) = (&old[front..old.len() - back], &new[front..new.len() - back]);
    if old.is_empty() && new.is_empty() {
        return Ok(());
    }
    let mut index = front as u32;
    let (mut i, mut j) = (0, 0);
    for (pair_old, pair_new) in align(old, new).into_iter().chain([(old.len(), new.len())]) {
        if i < pair_old {
            let gone: Vec<_> = old[i..pair_old].iter().map(|node| node.id.clone()).collect();
            edit.remove_blocks(&gone)?;
        }
        if j < pair_new {
            edit.insert_trees(parent, index, &new[j..pair_new])?;
            index += (pair_new - j) as u32;
        }
        // The pair: one block, changed where it differs.
        if let (Some(node), Some(block)) = (old.get(pair_old), new.get(pair_new)) {
            change(edit, node, block)?;
            index += 1;
        }
        (i, j) = (pair_old + 1, pair_new + 1);
    }
    Ok(())
}

/// Make a block say what another one of the same kind says.
fn change(edit: &mut Edit<'_>, node: &Node, block: &Block) -> Result<(), EditorError> {
    for key in node.attrs.keys().filter(|key| !block.attrs.contains_key(*key)) {
        edit.set_attr(&node.id, key, None)?;
    }
    for (key, value) in &block.attrs {
        if node.attrs.get(key) != Some(value) {
            edit.set_attr(&node.id, key, Some(value.clone()))?;
        }
    }
    if node.text != block.text {
        edit.set_inline(&node.id, &block.text)?;
    }
    sync_children(edit, Parent::Block(&node.id), &node.children, &block.children)
}

impl Editor {
    /// Make the document hold `blocks`, changing as little as possible.
    /// This is for a file that changed on disk: import it and hand the
    /// blocks in. Blocks that are the same stay the blocks they were. The
    /// change is not one of the user's, so undo skips it. Returns whether
    /// anything changed.
    pub fn sync_blocks(&mut self, blocks: &[Block]) -> Result<bool, EditorError> {
        let target = folio_markdown::canonical(blocks);
        let tree = self.doc.tree();
        let unchanged = tree.blocks.len() == target.len()
            && tree.blocks.iter().zip(&target).all(|(node, block)| same(node, block));
        if unchanged {
            return Ok(false);
        }
        self.end_typing();
        self.doc.edit(Origin::System, |edit| sync_children(edit, Parent::Root, &tree.blocks, &target))?;
        let _ = self.refresh().max_gone(self.drop_unlisted());
        if self.buffer.is_none() {
            // The block with the caret is gone. Start at the top.
            let tree = self.doc.tree();
            let schema = self.doc.schema();
            let first = tree.iter().find(|node| schema.spec(&node.kind).text != folio_model::TextKind::None);
            if let Some(first) = first {
                let top = folio_model::Position::new(first.id.clone(), 0, folio_model::Affinity::After);
                self.focus(&top)?;
            }
        }
        Ok(true)
    }

    /// The same for a Markdown text, read with the syntax of the editor.
    pub fn sync_markdown(&mut self, markdown: &str) -> Result<bool, EditorError> {
        let blocks = self.syntax.import(markdown);
        self.sync_blocks(&blocks)
    }
}
