//! The document: a Yrs doc holding a flat block map and child id arrays.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use yrs::types::Attrs as YAttrs;
use yrs::types::text::YChange;
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{
    Any, Array, ArrayPrelim, ArrayRef, Assoc, IndexedSequence, Map, MapPrelim, MapRef, Number, OffsetKind,
    Options, Out, ReadTxn, StateVector, Text, TextPrelim, TextRef, Transact, TransactionMut, UndoManager,
    Update,
};

use crate::block::Block;
use crate::diff::{Op, diff};
use crate::inline::{Atom, Inline, MarkValue, Marks, UnitKind, is_name};
use crate::position::{Affinity, Position, StickyPosition};
use crate::schema::Schema;
use crate::tree::{AttrValue, Attrs, BlockId, RawBlock, RawDoc, Tree, repair};

const BLOCKS: &str = "blocks";
const ROOT: &str = "root";
const KIND: &str = "kind";
const TEXT: &str = "text";
const CHILDREN: &str = "children";
const ATTR_PREFIX: &str = "a.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelError {
    UnknownBlock(BlockId),
    /// The move would put a block inside itself.
    Cycle(BlockId),
    InvalidUpdate(String),
    /// The inline content has a name or a mark value a document cannot
    /// store. See [`Inline::is_valid`].
    InvalidContent,
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModelError::UnknownBlock(id) => write!(f, "no block with id {id}"),
            ModelError::Cycle(id) => write!(f, "block {id} cannot move into itself"),
            ModelError::InvalidUpdate(reason) => write!(f, "invalid update: {reason}"),
            ModelError::InvalidContent => f.write_str("inline content with an invalid name or mark value"),
        }
    }
}

impl std::error::Error for ModelError {}

pub type Result<T> = std::result::Result<T, ModelError>;

/// Who made a change. Undo only tracks `Local`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// An edit by this user.
    Local,
    /// An update from another replica.
    Remote,
    /// A change by the program, such as an import, that undo should skip.
    System,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Origin::Local => "local",
            Origin::Remote => "remote",
            Origin::System => "system",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Parent<'a> {
    Root,
    Block(&'a BlockId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewBlock {
    pub kind: String,
    pub attrs: Attrs,
    pub text: Inline,
}

impl NewBlock {
    pub fn new(kind: impl Into<String>) -> Self {
        NewBlock { kind: kind.into(), attrs: Attrs::new(), text: Inline::new() }
    }

    pub fn text(mut self, text: Inline) -> Self {
        self.text = text;
        self
    }

    pub fn attr(mut self, key: impl Into<String>, value: impl Into<AttrValue>) -> Self {
        self.attrs.insert(key.into(), value.into());
        self
    }
}

pub struct Doc {
    ydoc: yrs::Doc,
    blocks: MapRef,
    root: ArrayRef,
    schema: Arc<Schema>,
    undo: UndoManager,
}

impl Doc {
    pub fn new(schema: Arc<Schema>) -> Self {
        Self::with_options(schema, Options::default())
    }

    /// A doc with a fixed Yrs client id. Two live replicas must never share
    /// one.
    pub fn with_client_id(schema: Arc<Schema>, client_id: u64) -> Self {
        Self::with_options(schema, Options::with_client_id(yrs::ClientID::new(client_id)))
    }

    fn with_options(schema: Arc<Schema>, mut options: Options) -> Self {
        // Offsets are UTF-8 bytes everywhere in Folio.
        options.offset_kind = OffsetKind::Bytes;
        let ydoc = yrs::Doc::with_options(options);
        let blocks = ydoc.get_or_insert_map(BLOCKS);
        let root = ydoc.get_or_insert_array(ROOT);
        // Changes join the open undo group until `close_undo_group`. The
        // editor decides where groups end, a timer does not.
        let mut undo = UndoManager::with_options(yrs::undo::Options {
            capture_timeout_millis: u64::MAX,
            tracked_origins: [yrs::Origin::from(Origin::Local.as_str())].into(),
            ..Default::default()
        });
        undo.expand_scope(&ydoc, &blocks);
        undo.expand_scope(&ydoc, &root);
        Doc { ydoc, blocks, root, schema, undo }
    }

    pub fn schema(&self) -> &Arc<Schema> {
        &self.schema
    }

    /// Run a group of changes as one transaction.
    pub fn edit<R>(&mut self, origin: Origin, f: impl FnOnce(&mut Edit<'_>) -> R) -> R {
        let mut edit = Edit { txn: self.ydoc.transact_mut_with(origin.as_str()), doc: self };
        f(&mut edit)
    }

    /// The stored state without repair.
    pub fn raw(&self) -> RawDoc {
        let txn = self.ydoc.transact();
        let blocks = self
            .blocks
            .iter(&txn)
            .filter_map(|(id, value)| match value {
                Out::YMap(map) => Some((BlockId::new(id), read_block(&txn, &map))),
                _ => None,
            })
            .collect();
        RawDoc { root: read_ids(&txn, &self.root), blocks }
    }

    /// The repaired tree. This reads the whole document.
    pub fn tree(&self) -> Tree {
        repair(&self.raw(), &self.schema)
    }

    /// The stored inline content of one block.
    pub fn inline(&self, id: &BlockId) -> Option<Inline> {
        let txn = self.ydoc.transact();
        let text = block_text(&txn, &self.blocks, id)?;
        Some(read_inline(&txn, &text))
    }

    /// The kind of one block.
    pub fn kind(&self, id: &BlockId) -> Option<String> {
        let txn = self.ydoc.transact();
        let Some(Out::YMap(map)) = self.blocks.get(&txn, id.as_str()) else { return None };
        match map.get(&txn, KIND) {
            Some(Out::Any(Any::String(kind))) => Some(kind.to_string()),
            _ => None,
        }
    }

    pub fn contains(&self, id: &BlockId) -> bool {
        self.blocks.contains_key(&self.ydoc.transact(), id.as_str())
    }

    pub fn state_vector(&self) -> Vec<u8> {
        self.ydoc.transact().state_vector().encode_v1()
    }

    /// Everything a replica with the given state vector is missing, or the
    /// whole document when there is none.
    pub fn encode_update(&self, remote_state: Option<&[u8]>) -> Result<Vec<u8>> {
        let state = match remote_state {
            Some(bytes) => StateVector::decode_v1(bytes).map_err(invalid)?,
            None => StateVector::default(),
        };
        Ok(self.ydoc.transact().encode_state_as_update_v1(&state))
    }

    pub fn apply_update(&mut self, update: &[u8]) -> Result<()> {
        let update = Update::decode_v1(update).map_err(invalid)?;
        let mut txn = self.ydoc.transact_mut_with(Origin::Remote.as_str());
        txn.apply_update(update).map_err(invalid)
    }

    /// End the current undo group. The next local change starts a new one.
    pub fn close_undo_group(&mut self) {
        self.undo.reset();
    }

    /// How many groups of local changes can be undone and redone.
    pub fn undo_depth(&self) -> (usize, usize) {
        (self.undo.undo_stack().len(), self.undo.redo_stack().len())
    }

    /// Take back the last group of local changes. Changes from other
    /// replicas stay. Returns whether there was something to undo.
    pub fn undo(&mut self) -> bool {
        self.undo.undo_blocking()
    }

    pub fn redo(&mut self) -> bool {
        self.undo.redo_blocking()
    }

    /// Attach a position to the content around it.
    pub fn stick(&self, position: &Position) -> Result<StickyPosition> {
        let txn = self.ydoc.transact();
        let text = block_text(&txn, &self.blocks, &position.block)
            .ok_or_else(|| ModelError::UnknownBlock(position.block.clone()))?;
        let offset = position.offset.min(text.len(&txn));
        let assoc = match position.affinity {
            Affinity::Before => Assoc::Before,
            Affinity::After => Assoc::After,
        };
        // Yrs has no item to stick to after the end, so the end of the text
        // follows the last character.
        let index = text
            .sticky_index(&txn, offset, assoc)
            .or_else(|| text.sticky_index(&txn, offset, Assoc::Before))
            .expect("an offset within the text has a sticky index");
        Ok(StickyPosition { block: position.block.clone(), index })
    }

    /// Where a sticky position is now, or `None` once its block is gone.
    pub fn resolve(&self, sticky: &StickyPosition) -> Option<Position> {
        let txn = self.ydoc.transact();
        block_text(&txn, &self.blocks, &sticky.block)?;
        let offset = sticky.index.get_offset(&txn)?;
        let affinity = match offset.assoc {
            Assoc::Before => Affinity::Before,
            Assoc::After => Affinity::After,
        };
        Some(Position { block: sticky.block.clone(), offset: offset.index, affinity })
    }
}

fn invalid(error: impl fmt::Display) -> ModelError {
    ModelError::InvalidUpdate(error.to_string())
}

/// An open transaction.
pub struct Edit<'a> {
    txn: TransactionMut<'a>,
    doc: &'a Doc,
}

impl Edit<'_> {
    fn block(&self, id: &BlockId) -> Result<MapRef> {
        match self.doc.blocks.get(&self.txn, id.as_str()) {
            Some(Out::YMap(map)) => Ok(map),
            _ => Err(ModelError::UnknownBlock(id.clone())),
        }
    }

    fn children(&self, parent: Parent<'_>) -> Result<ArrayRef> {
        match parent {
            Parent::Root => Ok(self.doc.root.clone()),
            Parent::Block(id) => match self.block(id)?.get(&self.txn, CHILDREN) {
                Some(Out::YArray(array)) => Ok(array),
                _ => Err(ModelError::UnknownBlock(id.clone())),
            },
        }
    }

    /// Insert a block at `index` among the parent's children. An index past
    /// the end appends.
    pub fn insert_block(&mut self, parent: Parent<'_>, index: u32, block: NewBlock) -> Result<BlockId> {
        let children = self.children(parent)?;
        let id = BlockId::random();
        let map = self.doc.blocks.insert(
            &mut self.txn,
            id.as_str(),
            MapPrelim::from([(KIND, Any::from(block.kind.as_str()))]),
        );
        for (key, value) in &block.attrs {
            map.insert(&mut self.txn, format!("{ATTR_PREFIX}{key}"), attr_to_any(value));
        }
        map.insert(&mut self.txn, TEXT, TextPrelim::new(""));
        map.insert(&mut self.txn, CHILDREN, ArrayPrelim::default());
        if !block.text.is_empty() {
            self.set_inline(&id, &block.text)?;
        }
        let index = index.min(children.len(&self.txn));
        children.insert(&mut self.txn, index, id.as_str());
        Ok(id)
    }

    /// Insert a block and everything below it. See [`Edit::insert_block`]
    /// for the index.
    pub fn insert_tree(&mut self, parent: Parent<'_>, index: u32, block: &Block) -> Result<BlockId> {
        let new = NewBlock { kind: block.kind.clone(), attrs: block.attrs.clone(), text: block.text.clone() };
        let id = self.insert_block(parent, index, new)?;
        for child in &block.children {
            self.insert_tree(Parent::Block(&id), u32::MAX, child)?;
        }
        Ok(id)
    }

    /// The repaired tree as this transaction sees it.
    fn tree(&self) -> Tree {
        let blocks = self
            .doc
            .blocks
            .iter(&self.txn)
            .filter_map(|(id, value)| match value {
                Out::YMap(map) => Some((BlockId::new(id), read_block(&self.txn, &map))),
                _ => None,
            })
            .collect();
        repair(&RawDoc { root: read_ids(&self.txn, &self.doc.root), blocks }, &self.doc.schema)
    }

    /// Delete a block and everything below it.
    ///
    /// "Below" means below it in the repaired tree. After two replicas
    /// moved the same block at once, two parents list it, and the tree
    /// shows it under one of them. Deleting the other parent leaves the
    /// block alone.
    pub fn remove_block(&mut self, id: &BlockId) -> Result<()> {
        self.block(id)?;
        let tree = self.tree();
        let mut doomed = vec![id.clone()];
        if let Some(node) = tree.find(id) {
            let below = Tree { blocks: node.children.clone() };
            doomed.extend(below.iter().map(|node| node.id.clone()));
        }
        for id in &doomed {
            self.unlink(id);
            self.doc.blocks.remove(&mut self.txn, id.as_str());
        }
        Ok(())
    }

    /// Move a block to `index` among the new parent's children. The index
    /// counts the children after the block has left its old place.
    pub fn move_block(&mut self, id: &BlockId, parent: Parent<'_>, index: u32) -> Result<()> {
        self.block(id)?;
        if let Parent::Block(target) = parent
            && self.is_within(target, id)
        {
            return Err(ModelError::Cycle(id.clone()));
        }
        let children = self.children(parent)?;
        self.unlink(id);
        let index = index.min(children.len(&self.txn));
        children.insert(&mut self.txn, index, id.as_str());
        Ok(())
    }

    pub fn set_kind(&mut self, id: &BlockId, kind: &str) -> Result<()> {
        self.block(id)?.insert(&mut self.txn, KIND, kind);
        Ok(())
    }

    /// Set an attribute, or remove it with `None`.
    pub fn set_attr(&mut self, id: &BlockId, key: &str, value: Option<AttrValue>) -> Result<()> {
        let map = self.block(id)?;
        let key = format!("{ATTR_PREFIX}{key}");
        match value {
            Some(value) => {
                map.insert(&mut self.txn, key, attr_to_any(&value));
            }
            None => {
                map.remove(&mut self.txn, &key);
            }
        }
        Ok(())
    }

    /// Make the block's text equal `target`, touching as little as possible
    /// so concurrent edits to the untouched parts merge cleanly.
    pub fn set_inline(&mut self, id: &BlockId, target: &Inline) -> Result<()> {
        if !target.is_valid() {
            return Err(ModelError::InvalidContent);
        }
        let text = block_text(&self.txn, &self.doc.blocks, id)
            .ok_or_else(|| ModelError::UnknownBlock(id.clone()))?;
        let current = read_inline(&self.txn, &text);
        if &current == target {
            return Ok(());
        }
        // Every step is its own Yrs call. `Text::apply_delta` would be one
        // call, but in Yrs 0.28 a deletion inside a delta records formats
        // that lie behind it as already in effect, and the insert that
        // follows gets the wrong marks.
        //
        // Steps carry offsets into the current text. Going back to front
        // keeps them valid, since a step only changes text at or behind
        // its own offset.
        for step in inline_steps(&current, target).into_iter().rev() {
            match step {
                Step::Remove { at, len } => text.remove_range(&mut self.txn, at, len),
                Step::Format { at, len, changes } => text.format(&mut self.txn, at, len, changes),
                Step::InsertText { at, text: chunk, marks } => {
                    text.insert_with_attributes(&mut self.txn, at, &chunk, marks_to_attrs(&marks));
                }
                Step::InsertAtom { at, atom, marks } => {
                    text.insert_embed_with_attributes(
                        &mut self.txn,
                        at,
                        atom_to_any(&atom),
                        marks_to_attrs(&marks),
                    );
                }
            }
        }
        debug_assert_eq!(&read_inline(&self.txn, &text), target);
        Ok(())
    }

    /// Remove every reference to the block from every child list.
    fn unlink(&mut self, id: &BlockId) {
        let mut arrays = vec![self.doc.root.clone()];
        for (_, value) in self.doc.blocks.iter(&self.txn) {
            if let Out::YMap(map) = value
                && let Some(Out::YArray(array)) = map.get(&self.txn, CHILDREN)
            {
                arrays.push(array);
            }
        }
        for array in arrays {
            let ids = read_ids(&self.txn, &array);
            for index in (0..ids.len()).rev() {
                if &ids[index] == id {
                    array.remove(&mut self.txn, index as u32);
                }
            }
        }
    }

    /// Whether `id` is `ancestor` or sits somewhere below it.
    fn is_within(&self, id: &BlockId, ancestor: &BlockId) -> bool {
        let mut pending = vec![ancestor.clone()];
        let mut seen = HashSet::new();
        while let Some(current) = pending.pop() {
            if &current == id {
                return true;
            }
            if seen.insert(current.clone())
                && let Ok(children) = self.children(Parent::Block(&current))
            {
                pending.extend(read_ids(&self.txn, &children));
            }
        }
        false
    }
}

fn block_text<T: ReadTxn>(txn: &T, blocks: &MapRef, id: &BlockId) -> Option<TextRef> {
    let Some(Out::YMap(map)) = blocks.get(txn, id.as_str()) else { return None };
    match map.get(txn, TEXT) {
        Some(Out::YText(text)) => Some(text),
        _ => None,
    }
}

fn read_ids<T: ReadTxn>(txn: &T, array: &ArrayRef) -> Vec<BlockId> {
    array
        .iter(txn)
        .filter_map(|value| match value {
            Out::Any(Any::String(id)) => Some(BlockId::new(id)),
            _ => None,
        })
        .collect()
}

fn read_block<T: ReadTxn>(txn: &T, map: &MapRef) -> RawBlock {
    let mut block =
        RawBlock { kind: String::new(), attrs: Attrs::new(), text: Inline::new(), children: Vec::new() };
    for (key, value) in map.iter(txn) {
        match (key, value) {
            (KIND, Out::Any(Any::String(kind))) => block.kind = kind.to_string(),
            (TEXT, Out::YText(text)) => block.text = read_inline(txn, &text),
            (CHILDREN, Out::YArray(array)) => block.children = read_ids(txn, &array),
            (key, Out::Any(any)) => {
                if let Some(name) = key.strip_prefix(ATTR_PREFIX)
                    && let Some(value) = attr_from_any(&any)
                {
                    block.attrs.insert(name.to_owned(), value);
                }
            }
            _ => {}
        }
    }
    block
}

fn read_inline<T: ReadTxn>(txn: &T, text: &TextRef) -> Inline {
    let mut inline = Inline::new();
    for chunk in text.diff(txn, YChange::identity) {
        let marks = chunk.attributes.as_deref().map(marks_from_attrs).unwrap_or_default();
        match chunk.insert {
            Out::Any(Any::String(text)) => inline.push_text(&text, &marks),
            Out::Any(embed) => inline.push_atom(atom_from_any(&embed), &marks),
            _ => {}
        }
    }
    inline
}

fn attr_to_any(value: &AttrValue) -> Any {
    match value {
        AttrValue::Str(value) => Any::from(value.as_str()),
        AttrValue::Bool(value) => Any::Bool(*value),
        AttrValue::Int(value) => Any::Number(Number::Int(*value)),
    }
}

fn attr_from_any(any: &Any) -> Option<AttrValue> {
    match any {
        Any::String(value) => Some(AttrValue::Str(value.to_string())),
        Any::Bool(value) => Some(AttrValue::Bool(*value)),
        Any::Number(Number::Int(value)) => Some(AttrValue::Int(*value)),
        Any::Number(Number::Float(value)) if value.fract() == 0.0 => Some(AttrValue::Int(*value as i64)),
        _ => None,
    }
}

fn string_map_to_any<'a>(map: impl IntoIterator<Item = (&'a String, &'a String)>) -> Any {
    let map: HashMap<String, Any> =
        map.into_iter().map(|(key, value)| (key.clone(), Any::from(value.as_str()))).collect();
    Any::Map(Arc::new(map))
}

fn string_map_from_any(any: &Any) -> std::collections::BTreeMap<String, String> {
    let Any::Map(map) = any else { return Default::default() };
    map.iter()
        .filter(|(key, _)| is_name(key))
        .filter_map(|(key, value)| match value {
            Any::String(value) => Some((key.clone(), value.to_string())),
            _ => None,
        })
        .collect()
}

fn marks_to_attrs(marks: &Marks) -> YAttrs {
    marks
        .iter()
        .map(|(name, value)| {
            let value = match value {
                MarkValue::On => Any::Bool(true),
                MarkValue::Attrs(attrs) => string_map_to_any(attrs),
            };
            (Arc::from(name.as_str()), value)
        })
        .collect()
}

/// Marks a document can hold. A replica that wrote something else is
/// broken, so names that fail [`is_name`] are left out.
fn marks_from_attrs(attrs: &YAttrs) -> Marks {
    attrs
        .iter()
        .filter(|(name, _)| is_name(name))
        .filter_map(|(name, value)| {
            let value = match value {
                Any::Null | Any::Undefined | Any::Bool(false) => return None,
                Any::Map(_) => match string_map_from_any(value) {
                    attrs if attrs.is_empty() => MarkValue::On,
                    attrs => MarkValue::Attrs(attrs),
                },
                _ => MarkValue::On,
            };
            Some((name.to_string(), value))
        })
        .collect()
}

fn atom_to_any(atom: &Atom) -> Any {
    let mut map = HashMap::new();
    map.insert("kind".to_owned(), Any::from(atom.kind.as_str()));
    map.insert("attrs".to_owned(), string_map_to_any(&atom.attrs));
    Any::Map(Arc::new(map))
}

fn atom_from_any(any: &Any) -> Atom {
    let unknown = || Atom::new("unknown");
    let Any::Map(map) = any else { return unknown() };
    let attrs = map.get("attrs").map(string_map_from_any).unwrap_or_default();
    match map.get("kind") {
        Some(Any::String(kind)) if is_name(kind) => Atom { kind: kind.to_string(), attrs },
        _ => Atom { attrs, ..unknown() },
    }
}

/// The attribute changes that turn `old` marks into `new` marks. Yrs removes
/// a format with a null value.
fn mark_changes(old: &Marks, new: &Marks) -> YAttrs {
    let mut changes = marks_to_attrs(new);
    changes.retain(|name, _| old.get(name.as_ref()) != new.get(name.as_ref()));
    for name in old.keys() {
        if !new.contains_key(name) {
            changes.insert(Arc::from(name.as_str()), Any::Null);
        }
    }
    changes
}

/// One change to a block's text. Offsets count in the text before any step
/// has run.
enum Step {
    Remove { at: u32, len: u32 },
    Format { at: u32, len: u32, changes: YAttrs },
    InsertText { at: u32, text: String, marks: Marks },
    InsertAtom { at: u32, atom: Atom, marks: Marks },
}

/// The steps that turn `current` into `target`, in text order. They do not
/// overlap, and neighbors of the same kind are merged.
fn inline_steps(current: &Inline, target: &Inline) -> Vec<Step> {
    let old = current.units();
    let new = target.units();
    let old_kinds: Vec<UnitKind<'_>> = old.iter().map(|unit| unit.kind).collect();
    let new_kinds: Vec<UnitKind<'_>> = new.iter().map(|unit| unit.kind).collect();

    let mut steps: Vec<Step> = Vec::new();
    let (mut i, mut j, mut offset) = (0, 0, 0);
    for op in diff(&old_kinds, &new_kinds) {
        match op {
            Op::Keep => {
                let len = old[i].kind.len();
                let changes = mark_changes(old[i].marks, new[j].marks);
                if !changes.is_empty() {
                    match steps.last_mut() {
                        Some(Step::Format { at, len: run, changes: last })
                            if *at + *run == offset && *last == changes =>
                        {
                            *run += len;
                        }
                        _ => steps.push(Step::Format { at: offset, len, changes }),
                    }
                }
                offset += len;
                i += 1;
                j += 1;
            }
            Op::Delete => {
                let len = old[i].kind.len();
                match steps.last_mut() {
                    Some(Step::Remove { at, len: run }) if *at + *run == offset => *run += len,
                    _ => steps.push(Step::Remove { at: offset, len }),
                }
                offset += len;
                i += 1;
            }
            Op::Insert => {
                let marks = new[j].marks;
                match new[j].kind {
                    UnitKind::Char(c) => match steps.last_mut() {
                        Some(Step::InsertText { at, text, marks: last })
                            if *at == offset && last == marks =>
                        {
                            text.push(c);
                        }
                        _ => steps.push(Step::InsertText {
                            at: offset,
                            text: c.to_string(),
                            marks: marks.clone(),
                        }),
                    },
                    UnitKind::Atom(atom) => {
                        steps.push(Step::InsertAtom { at: offset, atom: atom.clone(), marks: marks.clone() });
                    }
                }
                j += 1;
            }
        }
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::kind;

    /// Another program can put anything into the Yrs document. Names that
    /// the Markdown spelling cannot carry never reach a reader.
    #[test]
    fn reading_leaves_out_what_no_document_may_hold() {
        let mut doc = Doc::new(Arc::new(Schema::core()));
        let id = doc.edit(Origin::Local, |edit| {
            edit.insert_block(Parent::Root, 0, NewBlock::new(kind::PARAGRAPH).text(Inline::plain("ab")))
                .unwrap()
        });
        {
            let mut txn = doc.ydoc.transact_mut();
            let text = block_text(&txn, &doc.blocks, &id).unwrap();
            let named = |name: &str, value: Any| YAttrs::from([(Arc::from(name), value)]);
            text.format(&mut txn, 0, 1, named("not a name", Any::Bool(true)));
            text.format(&mut txn, 0, 1, named("strong", Any::Bool(true)));
            text.format(&mut txn, 1, 1, named("link", Any::Map(Arc::new(HashMap::new()))));
            let atom = HashMap::from([
                ("kind".to_owned(), Any::from("no/kind")),
                ("attrs".to_owned(), string_map_to_any([(&"no key".to_owned(), &"x".to_owned())])),
            ]);
            text.insert_embed(&mut txn, 0, Any::Map(Arc::new(atom)));
        }
        let mut expected = Inline::new();
        expected.push_atom(Atom::new("unknown"), &Marks::new());
        expected.push_text("a", &Marks::from([("strong".to_owned(), MarkValue::On)]));
        expected.push_text("b", &Marks::from([("link".to_owned(), MarkValue::On)]));
        let read = doc.inline(&id).unwrap();
        assert_eq!(read, expected);
        assert!(read.is_valid());
    }
}
