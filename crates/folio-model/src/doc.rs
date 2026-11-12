//! The document: a Yrs doc holding a flat block map and child id arrays.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use yrs::types::text::YChange;
use yrs::types::{Attrs as YAttrs, Delta};
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{
    Any, Array, ArrayPrelim, ArrayRef, Assoc, In, IndexedSequence, Map, MapPrelim, MapRef, Number,
    OffsetKind, Options, Out, ReadTxn, StateVector, Text, TextPrelim, TextRef, Transact, TransactionMut,
    Update,
};

use crate::diff::{Op, diff};
use crate::inline::{Atom, Inline, MarkValue, Marks, Unit, UnitKind};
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
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModelError::UnknownBlock(id) => write!(f, "no block with id {id}"),
            ModelError::Cycle(id) => write!(f, "block {id} cannot move into itself"),
            ModelError::InvalidUpdate(reason) => write!(f, "invalid update: {reason}"),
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
        Doc { ydoc, blocks, root, schema }
    }

    pub fn schema(&self) -> &Arc<Schema> {
        &self.schema
    }

    /// Run a group of changes as one transaction.
    pub fn edit<R>(&self, origin: Origin, f: impl FnOnce(&mut Edit<'_>) -> R) -> R {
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

    pub fn apply_update(&self, update: &[u8]) -> Result<()> {
        let update = Update::decode_v1(update).map_err(invalid)?;
        let mut txn = self.ydoc.transact_mut_with(Origin::Remote.as_str());
        txn.apply_update(update).map_err(invalid)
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

    /// Delete a block and everything below it.
    pub fn remove_block(&mut self, id: &BlockId) -> Result<()> {
        self.block(id)?;
        self.unlink(id);
        let mut pending = vec![id.clone()];
        let mut seen = HashSet::new();
        while let Some(id) = pending.pop() {
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Ok(children) = self.children(Parent::Block(&id)) {
                pending.extend(read_ids(&self.txn, &children));
            }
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
        let text = block_text(&self.txn, &self.doc.blocks, id)
            .ok_or_else(|| ModelError::UnknownBlock(id.clone()))?;
        let current = read_inline(&self.txn, &text);
        if &current == target {
            return Ok(());
        }
        text.apply_delta(&mut self.txn, inline_delta(&current, target));
        // Yrs tracks the formats in effect while it walks a delta, and that
        // tracking can go stale across deletions. Check the result and fix
        // what is left with explicit format calls.
        for _ in 0..3 {
            let now = read_inline(&self.txn, &text);
            if &now == target {
                return Ok(());
            }
            if same_units(&now, target) {
                for (offset, len, changes) in format_fixes(&now, target) {
                    text.format(&mut self.txn, offset, len, changes);
                }
            } else {
                let len = text.len(&self.txn);
                text.remove_range(&mut self.txn, 0, len);
                text.apply_delta(&mut self.txn, inline_delta(&Inline::new(), target));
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

fn marks_from_attrs(attrs: &YAttrs) -> Marks {
    attrs
        .iter()
        .filter_map(|(name, value)| {
            let value = match value {
                Any::Null | Any::Undefined | Any::Bool(false) => return None,
                Any::Map(_) => MarkValue::Attrs(string_map_from_any(value)),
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
    let Some(Any::String(kind)) = map.get("kind") else { return unknown() };
    Atom { kind: kind.to_string(), attrs: map.get("attrs").map(string_map_from_any).unwrap_or_default() }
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

fn same_units(a: &Inline, b: &Inline) -> bool {
    let (a, b) = (a.units(), b.units());
    a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| a.kind == b.kind)
}

/// Format calls, as `(offset, length, changes)`, that turn the marks of
/// `current` into those of `target`. Both must hold the same units.
fn format_fixes(current: &Inline, target: &Inline) -> Vec<(u32, u32, YAttrs)> {
    let mut fixes: Vec<(u32, u32, YAttrs)> = Vec::new();
    let mut offset = 0;
    for (old, new) in current.units().iter().zip(target.units()) {
        let len = old.kind.len();
        let changes = mark_changes(old.marks, new.marks);
        if !changes.is_empty() {
            match fixes.last_mut() {
                Some((start, run, last)) if *start + *run == offset && *last == changes => *run += len,
                _ => fixes.push((offset, len, changes)),
            }
        }
        offset += len;
    }
    fixes
}

fn inline_delta(current: &Inline, target: &Inline) -> Vec<Delta<In>> {
    let old = current.units();
    let new = target.units();
    let old_kinds: Vec<UnitKind<'_>> = old.iter().map(|unit| unit.kind).collect();
    let new_kinds: Vec<UnitKind<'_>> = new.iter().map(|unit| unit.kind).collect();

    let mut delta = DeltaBuilder::default();
    let (mut i, mut j) = (0, 0);
    for op in diff(&old_kinds, &new_kinds) {
        match op {
            Op::Keep => {
                delta.retain(old[i].kind.len(), mark_changes(old[i].marks, new[j].marks));
                i += 1;
                j += 1;
            }
            Op::Delete => {
                delta.delete(old[i].kind.len());
                i += 1;
            }
            Op::Insert => {
                delta.insert(new[j]);
                j += 1;
            }
        }
    }
    delta.finish()
}

/// Collects delta steps and merges neighbors of the same kind.
#[derive(Default)]
struct DeltaBuilder {
    steps: Vec<Delta<In>>,
    /// Text waiting to be inserted, with its marks.
    pending: Option<(String, Marks)>,
}

impl DeltaBuilder {
    fn flush(&mut self) {
        if let Some((text, marks)) = self.pending.take() {
            self.steps.push(Delta::Inserted(In::Any(Any::from(text)), boxed(marks_to_attrs(&marks))));
        }
    }

    fn retain(&mut self, len: u32, changes: YAttrs) {
        self.flush();
        if let Some(Delta::Retain(last_len, last_changes)) = self.steps.last_mut()
            && last_changes.as_deref().cloned().unwrap_or_default() == changes
        {
            *last_len += len;
            return;
        }
        self.steps.push(Delta::Retain(len, boxed(changes)));
    }

    fn delete(&mut self, len: u32) {
        self.flush();
        if let Some(Delta::Deleted(last_len)) = self.steps.last_mut() {
            *last_len += len;
            return;
        }
        self.steps.push(Delta::Deleted(len));
    }

    fn insert(&mut self, unit: Unit<'_>) {
        match unit.kind {
            UnitKind::Char(c) => match &mut self.pending {
                Some((text, marks)) if marks == unit.marks => text.push(c),
                _ => {
                    self.flush();
                    self.pending = Some((c.to_string(), unit.marks.clone()));
                }
            },
            UnitKind::Atom(atom) => {
                self.flush();
                self.steps
                    .push(Delta::Inserted(In::Any(atom_to_any(atom)), boxed(marks_to_attrs(unit.marks))));
            }
        }
    }

    fn finish(mut self) -> Vec<Delta<In>> {
        self.flush();
        // A trailing retain without changes does nothing.
        while matches!(self.steps.last(), Some(Delta::Retain(_, None))) {
            self.steps.pop();
        }
        self.steps
    }
}

fn boxed(attrs: YAttrs) -> Option<Box<YAttrs>> {
    (!attrs.is_empty()).then(|| Box::new(attrs))
}
