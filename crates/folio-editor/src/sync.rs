//! Taking in a document that changed somewhere else, such as a file that
//! another program wrote.
//!
//! The new blocks are compared with the tree and only what differs is
//! written. A block that is the same keeps its identity, so the caret, a
//! selection, findings and what other replicas did to it all stay where
//! they are.

use std::borrow::Cow;
use std::hash::{DefaultHasher, Hash, Hasher};

use folio_markdown::attr;
use folio_model::{AttrValue, Attrs, Block, Edit, Inline, Node, Origin, Parent, Span, kind};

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

/// Hash block attributes directly into `hasher` without allocating.
fn hash_attrs(attrs: &Attrs, hasher: &mut impl Hasher) {
    attrs.len().hash(hasher);
    for (key, value) in attrs {
        key.hash(hasher);
        match value {
            AttrValue::Str(s) => {
                0u8.hash(hasher);
                s.hash(hasher);
            }
            AttrValue::Bool(b) => {
                1u8.hash(hasher);
                b.hash(hasher);
            }
            AttrValue::Int(n) => {
                2u8.hash(hasher);
                n.hash(hasher);
            }
        }
    }
}

/// Hash inline content directly into `hasher` without allocating.
fn hash_inline(text: &Inline, hasher: &mut impl Hasher) {
    let spans = text.spans();
    spans.len().hash(hasher);
    for span in spans {
        match span {
            Span::Text { text, marks } => {
                0u8.hash(hasher);
                text.hash(hasher);
                marks.hash(hasher);
            }
            Span::Atom { atom, marks } => {
                1u8.hash(hasher);
                atom.hash(hasher);
                marks.hash(hasher);
            }
        }
    }
}

/// A number that is the same for a node and a block that are the same.
fn node_print(node: &Node) -> u64 {
    let mut hasher = DefaultHasher::new();
    node.kind.hash(&mut hasher);
    hash_attrs(&node.attrs, &mut hasher);
    hash_inline(&node.text, &mut hasher);
    node.children.len().hash(&mut hasher);
    for child in &node.children {
        node_print(child).hash(&mut hasher);
    }
    hasher.finish()
}

fn block_print(block: &Block) -> u64 {
    let mut hasher = DefaultHasher::new();
    block.kind.hash(&mut hasher);
    hash_attrs(&block.attrs, &mut hasher);
    hash_inline(&block.text, &mut hasher);
    block.children.len().hash(&mut hasher);
    for child in &block.children {
        block_print(child).hash(&mut hasher);
    }
    hasher.finish()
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
fn shallow_print(kind: &str, text: &Inline) -> u64 {
    let mut hasher = DefaultHasher::new();
    kind.hash(&mut hasher);
    hash_inline(text, &mut hasher);
    hasher.finish()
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
        let mut out = Vec::with_capacity(pairs.len());
        let (mut i, mut j) = (0, 0);
        for (keep_old, keep_new) in pairs.into_iter().chain([ends]) {
            if i < keep_old && j < keep_new {
                out.extend(look(i..keep_old, j..keep_new));
            }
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
    let pairs = refine(pairs, ends, |olds, news| {
        let old_prints: Vec<u64> =
            old[olds.clone()].iter().map(|node| shallow_print(&node.kind, &node.text)).collect();
        let new_prints: Vec<u64> =
            new[news.clone()].iter().map(|block| shallow_print(&block.kind, &block.text)).collect();
        let found = kept(&old_prints, &new_prints);
        found.into_iter().map(|(i, j)| (olds.start + i, news.start + j)).collect()
    });
    // Blocks whose text was edited: the next new block of the kind that
    // reads alike.
    let pairs = refine(pairs, ends, |olds, news| {
        let mut found = Vec::new();
        if olds.len().max(news.len()) > MAX_REWRITE {
            return found;
        }
        let old_texts: Vec<String> = old[olds.clone()].iter().map(|node| node.text.plain_text()).collect();
        let new_texts: Vec<String> = new[news.clone()].iter().map(|block| block.text.plain_text()).collect();
        let mut from = news.start;
        for i in olds.clone() {
            let old_text = &old_texts[i - olds.start];
            // Not far ahead: an edit moves a block by a few places, and
            // a long stretch of new blocks must not cost its square.
            let alike = (from..news.end.min(from + NEAR))
                .find(|j| old[i].kind == new[*j].kind && similar(old_text, &new_texts[*j - news.start]));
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

/// The largest number a list item can carry in CommonMark (mirrors `folio-markdown`).
const MAX_NUMBER: i64 = 999_999_999;

/// Conservative check for whether a single `block` (excluding its children) is
/// already in [`folio_markdown::canonical`] form.
fn is_canonical_block(block: &Block) -> bool {
    match block.kind.as_str() {
        kind::HEADING => {
            matches!(block.attrs.get(attr::LEVEL), Some(AttrValue::Int(level)) if (1..=6).contains(level))
        }
        kind::LIST_ITEM => {
            if block.attrs.get(attr::ORDERED) == Some(&AttrValue::Bool(true)) {
                match block.attrs.get(attr::START) {
                    None => true,
                    // `start == 1` depends on whether the previous sibling is a native ordered item;
                    // fall back to `folio_markdown::canonical` in that rare case.
                    Some(AttrValue::Int(start)) => (0..=MAX_NUMBER).contains(start) && *start != 1,
                    _ => false,
                }
            } else {
                !block.attrs.contains_key(attr::ORDERED) && !block.attrs.contains_key(attr::START)
            }
        }
        kind::CODE_BLOCK => match block.attrs.get(attr::INFO) {
            None => true,
            Some(AttrValue::Str(info)) => !info.is_empty(),
            _ => false,
        },
        kind::TABLE => {
            let columns = block.children.iter().map(|row| row.children.len()).max().unwrap_or(0);
            let rows_even =
                block.children.iter().all(|row| row.kind != kind::TABLE_ROW || row.children.len() == columns);
            let align_ok = match block.attrs.get(attr::ALIGN) {
                None => true,
                Some(AttrValue::Str(align)) => {
                    align.len() == columns
                        && align.bytes().all(|b| matches!(b, b'l' | b'c' | b'r' | b'-'))
                        && align.bytes().any(|b| b != b'-')
                }
                _ => false,
            };
            rows_even && align_ok
        }
        _ => true,
    }
}

/// Conservative check for whether `blocks` is already in [`folio_markdown::canonical`]
/// form, so `sync_blocks` can borrow `blocks` without cloning the whole tree.
/// Returning `false` simply falls back to `folio_markdown::canonical(blocks)`.
fn is_canonical(blocks: &[Block]) -> bool {
    blocks.iter().all(|block| is_canonical_block(block) && is_canonical(&block.children))
}

/// Whether `node` and `block` are equal and `block`'s subtree is already canonical.
fn same_and_canonical(node: &Node, block: &Block) -> bool {
    node.kind == block.kind
        && is_canonical_block(block)
        && node.attrs == block.attrs
        && node.text == block.text
        && node.children.len() == block.children.len()
        && node.children.iter().zip(&block.children).all(|(node, block)| same_and_canonical(node, block))
}

impl Editor {
    /// Make the document hold `blocks`, changing as little as possible.
    /// This is for a file that changed on disk: import it and hand the
    /// blocks in. Blocks that are the same stay the blocks they were. The
    /// change is not one of the user's, so undo skips it. Returns whether
    /// anything changed.
    pub fn sync_blocks(&mut self, blocks: &[Block]) -> Result<bool, EditorError> {
        let tree = self.doc.tree();
        if tree.blocks.len() == blocks.len()
            && tree.blocks.iter().zip(blocks).all(|(node, block)| same_and_canonical(node, block))
        {
            return Ok(false);
        }
        let target: Cow<'_, [Block]> = if is_canonical(blocks) {
            Cow::Borrowed(blocks)
        } else {
            let canonical = folio_markdown::canonical(blocks);
            if tree.blocks.len() == canonical.len()
                && tree.blocks.iter().zip(&canonical).all(|(node, block)| same(node, block))
            {
                return Ok(false);
            }
            Cow::Owned(canonical)
        };
        self.end_typing();
        self.doc.edit(Origin::System, |edit| sync_children(edit, Parent::Root, &tree.blocks, &target))?;
        let _ = self.refresh().max_gone(self.drop_unlisted());
        // When the block with the caret is gone, start at the top.
        self.keep_caret(None);
        Ok(true)
    }

    /// The same for a Markdown text, read with the syntax of the editor.
    /// An empty text is one empty paragraph, as when it opens.
    pub fn sync_markdown(&mut self, markdown: &str) -> Result<bool, EditorError> {
        let blocks = crate::editor::import(markdown, &self.syntax);
        self.sync_blocks(&blocks)
    }
}
