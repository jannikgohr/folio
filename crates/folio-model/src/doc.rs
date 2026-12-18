//! The document: a Yrs doc holding a flat block map and child id arrays.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use yrs::types::text::YChange;
use yrs::types::{Attrs as YAttrs, DeepObservable, Event, PathSegment};
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{
    Any, Array, ArrayPrelim, ArrayRef, Assoc, IndexedSequence, Map, MapPrelim, MapRef, Number, OffsetKind,
    Options, Out, ReadTxn, StateVector, Text, TextPrelim, TextRef, Transact, TransactionMut, UndoManager,
    Update,
};

use crate::block::Block;
use crate::cache::{Cache, Changes};
use crate::diff::{Op, diff};
use crate::inline::{Atom, Inline, MarkValue, Marks, Span, UnitKind, is_name};
use crate::position::{Affinity, Position, StickyPosition};
use crate::schema::Schema;
use crate::tree::{AttrValue, Attrs, BlockId, IdSet, Node, RawBlock, RawDoc, Tree, repair};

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
    pub(crate) ydoc: yrs::Doc,
    blocks: MapRef,
    root: ArrayRef,
    schema: Arc<Schema>,
    undo: UndoManager,
    /// The stored state and the repaired tree as plain values, so that a
    /// reader does not go through Yrs for every block.
    cache: RefCell<Cache>,
    /// What changed in Yrs since the cache was last brought up to date.
    /// Observers fill it on every transaction, local or not.
    stale: Arc<Mutex<Stale>>,
    /// What the document did since it was made, for the host to follow.
    outbox: Arc<Mutex<Outbox>>,
}

#[derive(Default)]
struct Outbox {
    /// Counts every transaction that changed something, whoever made it.
    version: u64,
    /// Whether updates are kept for the host to send on.
    sharing: bool,
    /// The update of every transaction that changed something, oldest
    /// first, and whether it came from another replica.
    updates: Vec<(Vec<u8>, bool)>,
}

#[derive(Default)]
struct Stale {
    blocks: IdSet,
    root: bool,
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
        // Yrs would delete formatting that an update from another replica
        // leaves redundant, as a local change inside the remote transaction
        // that no other replica hears of. A later local insert can rely on
        // such a marker, so the replicas would disagree on its marks.
        options.cleanup_formatting = false;
        let ydoc = yrs::Doc::with_options(options);
        let blocks = ydoc.get_or_insert_map(BLOCKS);
        let root = ydoc.get_or_insert_array(ROOT);
        // Changes join the open undo group until `close_undo_group`. The
        // editor decides where groups end, a timer does not, so the clock
        // is a constant. Yrs has no system clock on Wasm, and it joins a
        // change to the group only after a change stamped above zero.
        let mut undo = UndoManager::with_options(yrs::undo::Options {
            capture_timeout_millis: u64::MAX,
            tracked_origins: [yrs::Origin::from(Origin::Local.as_str())].into(),
            capture_transaction: None,
            timestamp: Arc::new(|| 1),
            init_undo_stack: Vec::new(),
            init_redo_stack: Vec::new(),
        });
        undo.expand_scope(&ydoc, &blocks);
        undo.expand_scope(&ydoc, &root);

        let stale = Arc::new(Mutex::new(Stale::default()));
        let seen = stale.clone();
        blocks.observe_deep("folio-cache", move |txn, events| {
            let mut stale = seen.lock().expect("no reader panics while it holds the lock");
            for event in events.iter() {
                match event.path().front() {
                    // Something inside a block: its text, children or attributes.
                    Some(PathSegment::Key(id)) => {
                        stale.blocks.insert(BlockId::new(id.clone()));
                    }
                    // The block map itself: blocks came or went.
                    None => {
                        if let Event::Map(event) = event {
                            stale.blocks.extend(event.keys(txn).keys().map(|id| BlockId::new(id.clone())));
                        }
                    }
                    Some(PathSegment::Index(_)) => {}
                }
            }
        });
        let seen = stale.clone();
        root.observe_deep("folio-cache", move |_, _| {
            seen.lock().expect("no reader panics while it holds the lock").root = true;
        });
        let outbox = Arc::new(Mutex::new(Outbox::default()));
        let out = outbox.clone();
        ydoc.observe_transaction_cleanup("folio-version", move |_, event| {
            // A transaction that only read leaves both as they were.
            if event.before_state != event.after_state || !event.delete_set.is_empty() {
                out.lock().expect("no reader panics while it holds the lock").version += 1;
            }
        })
        .expect("nothing else holds the new document");
        Doc { ydoc, blocks, root, schema, undo, cache: RefCell::default(), stale, outbox }
    }

    pub fn schema(&self) -> &Arc<Schema> {
        &self.schema
    }

    /// Run a group of changes as one transaction.
    pub fn edit<R>(&mut self, origin: Origin, f: impl FnOnce(&mut Edit<'_>) -> R) -> R {
        self.refresh();
        let mut edit = Edit {
            txn: self.ydoc.transact_mut_with(origin.as_str()),
            doc: self,
            touched: Vec::new(),
            root_touched: false,
            seed_ids: None,
        };
        f(&mut edit)
    }

    /// Read the whole stored state from Yrs.
    fn read_all(&self) -> RawDoc {
        let txn = self.ydoc.transact();
        let mut blocks =
            crate::tree::IdMap::with_capacity_and_hasher(self.blocks.len(&txn) as usize, Default::default());
        for (id, value) in self.blocks.iter(&txn) {
            if let Out::YMap(map) = value {
                blocks.insert(BlockId::new(id), read_block(&txn, &map));
            }
        }
        RawDoc { root: read_ids(&txn, &self.root), blocks }
    }

    /// Bring the cache up to date: read again what the observers saw
    /// change, and nothing else.
    fn refresh(&self) {
        let stale = std::mem::take(&mut *self.stale.lock().expect("no observer panics"));
        let mut cache = self.cache.borrow_mut();
        if !cache.loaded {
            cache.load(self.read_all());
            return;
        }
        if stale.blocks.is_empty() && !stale.root {
            return;
        }
        let txn = self.ydoc.transact();
        let changes = stale
            .blocks
            .into_iter()
            .map(|id| {
                let block = match self.blocks.get(&txn, id.as_str()) {
                    Some(Out::YMap(map)) => Some(read_block(&txn, &map)),
                    _ => None,
                };
                (id, block)
            })
            .collect();
        let root = stale.root.then(|| read_ids(&txn, &self.root));
        cache.update(changes, root, &self.schema);
    }

    /// The stored state without repair.
    pub fn raw(&self) -> RawDoc {
        self.refresh();
        self.cache.borrow().raw.clone()
    }

    /// The repaired tree. It is built again only after a change.
    pub fn tree(&self) -> Arc<Tree> {
        self.refresh();
        self.cached_tree()
    }

    /// What changed since the last call. A view asks this before it
    /// draws, to know how much of the document it has to read again.
    pub fn take_changes(&self) -> Changes {
        self.refresh();
        self.cache.borrow_mut().take_changes()
    }

    fn cached_tree(&self) -> Arc<Tree> {
        self.cache.borrow_mut().tree(&self.schema)
    }

    /// Whether the cache agrees with what Yrs holds, and the tree that
    /// was kept up to date step by step with one built from scratch. Tests
    /// call this after every change.
    #[doc(hidden)]
    pub fn cache_is_current(&self) -> bool {
        let fresh = self.read_all();
        *self.tree() == repair(&fresh, &self.schema)
            && self.cache.borrow().raw == fresh
            && self.cache.borrow().locations_are_valid()
    }

    /// The stored inline content of one block.
    pub fn inline(&self, id: &BlockId) -> Option<Inline> {
        self.refresh();
        self.cache.borrow().raw.blocks.get(id).map(|block| block.text.clone())
    }

    /// The kind of one block.
    pub fn kind(&self, id: &BlockId) -> Option<String> {
        self.refresh();
        self.cache.borrow().raw.blocks.get(id).map(|block| block.kind.clone())
    }

    /// One attribute of one block.
    pub fn attr(&self, id: &BlockId, key: &str) -> Option<AttrValue> {
        self.refresh();
        self.cache.borrow().raw.blocks.get(id).and_then(|block| block.attrs.get(key).cloned())
    }

    pub fn contains(&self, id: &BlockId) -> bool {
        self.refresh();
        self.cache.borrow().raw.blocks.contains_key(id)
    }

    /// A number that grows with every change to the document: a local
    /// edit, an undo, an update from another replica. Two readings that
    /// are equal mean that nothing happened between them. Deleting text
    /// counts, which the state vector does not show.
    pub fn version(&self) -> u64 {
        self.outbox.lock().expect("no reader panics while it holds the lock").version
    }

    /// Start keeping what the document gains for [`take_updates`] and
    /// [`take_all_updates`]. A replica that joins later gets the whole
    /// document from [`encode_update`].
    ///
    /// [`take_updates`]: Self::take_updates
    /// [`take_all_updates`]: Self::take_all_updates
    /// [`encode_update`]: Self::encode_update
    pub fn share_updates(&self) {
        let mut outbox = self.outbox.lock().expect("no reader panics while it holds the lock");
        if std::mem::replace(&mut outbox.sharing, true) {
            return;
        }
        // Writing an update out costs a little on every change, so it
        // only happens once someone wants them.
        let out = self.outbox.clone();
        let remote = yrs::Origin::from(Origin::Remote.as_str());
        let observed = self.ydoc.observe_update_v1("folio-outbox", move |txn, event| {
            let mut out = out.lock().expect("no reader panics while it holds the lock");
            out.updates.push((event.update.clone(), txn.origin() == Some(&remote)));
        });
        outbox.sharing = observed.is_ok();
    }

    /// The updates since the last call, for the other replicas: every
    /// change that was made here, undo included. What came from another
    /// replica is not among them.
    pub fn take_updates(&self) -> Vec<Vec<u8>> {
        let updates = self.take_all_updates().into_iter();
        updates.filter(|(_, remote)| !*remote).map(|(update, _)| update).collect()
    }

    /// The updates since the last call, those from other replicas too, as
    /// a Yjs document reports them, and whether each came from another
    /// replica. Of a run of transactions from one side it gives one
    /// update. An update that brought nothing new is not among them.
    pub fn take_all_updates(&self) -> Vec<(Vec<u8>, bool)> {
        let updates = std::mem::take(
            &mut self.outbox.lock().expect("no reader panics while it holds the lock").updates,
        );
        let mut merged: Vec<(Vec<Vec<u8>>, bool)> = Vec::new();
        for (update, remote) in updates {
            match merged.last_mut() {
                Some((run, side)) if *side == remote => run.push(update),
                _ => merged.push((vec![update], remote)),
            }
        }
        merged
            .into_iter()
            .map(|(mut run, remote)| match run.len() {
                1 => (run.remove(0), remote),
                _ => (yrs::merge_updates_v1(&run).expect("Yrs reads the updates it wrote"), remote),
            })
            .collect()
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
    /// Blocks this transaction changed and the cache has not seen yet.
    touched: Vec<BlockId>,
    root_touched: bool,
    /// Where a seed takes the ids of new blocks from. A seed also writes
    /// marks one at a time, see [`Doc::seed`].
    pub(crate) seed_ids: Option<Box<dyn FnMut() -> BlockId>>,
}

impl Edit<'_> {
    fn block(&self, id: &BlockId) -> Result<MapRef> {
        match self.doc.blocks.get(&self.txn, id.as_str()) {
            Some(Out::YMap(map)) => Ok(map),
            _ => Err(ModelError::UnknownBlock(id.clone())),
        }
    }

    fn touch(&mut self, parent: Parent<'_>) {
        match parent {
            Parent::Root => self.root_touched = true,
            Parent::Block(id) => self.touched.push(id.clone()),
        }
    }

    /// Bring the document's cache up to date with this transaction.
    fn flush(&mut self) {
        if self.touched.is_empty() && !self.root_touched {
            return;
        }
        let mut seen = IdSet::default();
        let changes = self
            .touched
            .drain(..)
            .filter(|id| seen.insert(id.clone()))
            .map(|id| {
                let block = match self.doc.blocks.get(&self.txn, id.as_str()) {
                    Some(Out::YMap(map)) => Some(read_block(&self.txn, &map)),
                    _ => None,
                };
                (id, block)
            })
            .collect();
        let root = std::mem::take(&mut self.root_touched).then(|| read_ids(&self.txn, &self.doc.root));
        self.doc.cache.borrow_mut().update(changes, root, &self.doc.schema);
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

    /// Create a block that no parent lists yet, returning its id and empty
    /// child list.
    fn create(&mut self, kind: &str, attrs: &Attrs, text: &Inline) -> Result<(BlockId, ArrayRef)> {
        if !text.is_valid() {
            return Err(ModelError::InvalidContent);
        }
        let id = self.seed_ids.as_mut().map_or_else(BlockId::random, |next| next());
        let map =
            self.doc.blocks.insert(&mut self.txn, id.as_str(), MapPrelim::from([(KIND, Any::from(kind))]));
        for (key, value) in attrs {
            map.insert(&mut self.txn, format!("{ATTR_PREFIX}{key}"), attr_to_any(value));
        }
        let plain = match text.spans() {
            [Span::Text { text, marks }] if self.seed_ids.is_none() && marks.is_empty() => {
                Some(text.as_str())
            }
            _ => None,
        };
        let text_ref = map.insert(&mut self.txn, TEXT, TextPrelim::new(plain.unwrap_or("")));
        let children = map.insert(&mut self.txn, CHILDREN, ArrayPrelim::default());
        if plain.is_none() && !text.is_empty() {
            self.write_inline_empty(&text_ref, text);
        }
        self.touched.push(id.clone());
        Ok((id, children))
    }

    /// Write `target` directly into an empty `TextRef`.
    fn write_inline_empty(&mut self, text_ref: &TextRef, target: &Inline) {
        let mut offset = 0u32;
        for span in target.spans() {
            match span {
                Span::Text { text, marks } if self.seed_ids.is_some() => {
                    text_ref.insert_with_attributes(&mut self.txn, offset, text, YAttrs::new());
                    if !marks.is_empty() {
                        format_one_by_one(&mut self.txn, text_ref, offset, text.len() as u32, marks);
                    }
                    offset += text.len() as u32;
                }
                Span::Atom { atom, marks } if self.seed_ids.is_some() => {
                    text_ref.insert_embed_with_attributes(
                        &mut self.txn,
                        offset,
                        atom_to_any(atom),
                        YAttrs::new(),
                    );
                    if !marks.is_empty() {
                        format_one_by_one(&mut self.txn, text_ref, offset, 1, marks);
                    }
                    offset += 1;
                }
                Span::Text { text, marks } => {
                    text_ref.insert_with_attributes(&mut self.txn, offset, text, marks_to_attrs(marks));
                    offset += text.len() as u32;
                }
                Span::Atom { atom, marks } => {
                    text_ref.insert_embed_with_attributes(
                        &mut self.txn,
                        offset,
                        atom_to_any(atom),
                        marks_to_attrs(marks),
                    );
                    offset += 1;
                }
            }
        }
        debug_assert_eq!(&read_inline(&self.txn, text_ref), target);
    }

    /// Insert a block at `index` among the parent's children. An index past
    /// the end appends.
    pub fn insert_block(&mut self, parent: Parent<'_>, index: u32, block: NewBlock) -> Result<BlockId> {
        let children = self.children(parent)?;
        let (id, _) = self.create(&block.kind, &block.attrs, &block.text)?;
        let index = index.min(children.len(&self.txn));
        children.insert(&mut self.txn, index, id.as_str());
        self.touch(parent);
        Ok(id)
    }

    /// Insert a block and everything below it. See [`Edit::insert_block`]
    /// for the index.
    pub fn insert_tree(&mut self, parent: Parent<'_>, index: u32, block: &Block) -> Result<BlockId> {
        Ok(self.insert_trees(parent, index, std::slice::from_ref(block))?.remove(0))
    }

    /// Insert several blocks in a row, each with everything below it. A
    /// whole file goes in this way, with one write per list of children.
    pub fn insert_trees(&mut self, parent: Parent<'_>, index: u32, blocks: &[Block]) -> Result<Vec<BlockId>> {
        let children = self.children(parent)?;
        let ids = blocks.iter().map(|block| self.create_tree(block)).collect::<Result<Vec<_>>>()?;
        let index = index.min(children.len(&self.txn));
        children.insert_range(&mut self.txn, index, ids.iter().map(BlockId::as_str));
        self.touch(parent);
        Ok(ids)
    }

    fn create_tree(&mut self, block: &Block) -> Result<BlockId> {
        let (id, children) = self.create(&block.kind, &block.attrs, &block.text)?;
        if !block.children.is_empty() {
            let below =
                block.children.iter().map(|child| self.create_tree(child)).collect::<Result<Vec<_>>>()?;
            children.insert_range(&mut self.txn, 0, below.iter().map(BlockId::as_str));
        }
        Ok(id)
    }

    /// The repaired tree as this transaction sees it.
    fn tree(&mut self) -> Arc<Tree> {
        self.flush();
        self.doc.cached_tree()
    }

    /// Delete a block and everything below it.
    ///
    /// "Below" means below it in the repaired tree. After two replicas
    /// moved the same block at once, two parents list it, and the tree
    /// shows it under one of them. Deleting the other parent leaves the
    /// block alone.
    pub fn remove_block(&mut self, id: &BlockId) -> Result<()> {
        self.remove_blocks(std::slice::from_ref(id))
    }

    /// Delete several blocks and everything below them, in one go. For
    /// many blocks this is far cheaper than one call each.
    pub fn remove_blocks(&mut self, ids: &[BlockId]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        for id in ids {
            self.block(id)?;
        }
        let tree = self.tree();
        let mut doomed: IdSet = ids.iter().cloned().collect();
        if let [only] = ids {
            let cache = self.doc.cache.borrow();
            if let Some(node) = cache.find_in_tree(&tree, only) {
                collect_all_ids(&node.children, &mut doomed);
            }
        } else {
            collect_doomed(&tree.blocks, false, &mut doomed);
        }
        // Every list that names one of them lets go of it. The lists of
        // the blocks that go themselves need no care.
        let (in_root, parents) = {
            let cache = self.doc.cache.borrow();
            if cache.is_complete_mirror() {
                let mut in_root = false;
                let mut seen_parents = IdSet::default();
                let mut parents = Vec::new();
                for id in &doomed {
                    match cache.parent_of(id) {
                        Some(None) => in_root = true,
                        Some(Some(parent))
                            if !doomed.contains(parent) && seen_parents.insert(parent.clone()) =>
                        {
                            parents.push(parent.clone());
                        }
                        _ => {}
                    }
                }
                (in_root, parents)
            } else {
                let parents: Vec<BlockId> = cache
                    .raw
                    .blocks
                    .iter()
                    .filter(|(parent, block)| {
                        // Most blocks have no children, and most calls remove
                        // one block. Both are checked without hashing.
                        let lists = match ids {
                            [only] if doomed.len() == 1 => block.children.contains(only),
                            _ => block.children.iter().any(|child| doomed.contains(child)),
                        };
                        lists && !doomed.contains(*parent)
                    })
                    .map(|(parent, _)| parent.clone())
                    .collect();
                let in_root = match ids {
                    [only] if doomed.len() == 1 => cache.raw.root.contains(only),
                    _ => cache.raw.root.iter().any(|child| doomed.contains(child)),
                };
                (in_root, parents)
            }
        };
        let mut arrays = Vec::new();
        if in_root {
            arrays.push(self.doc.root.clone());
            self.root_touched = true;
        }
        for parent in parents {
            if let Ok(array) = self.children(Parent::Block(&parent)) {
                arrays.push(array);
                self.touched.push(parent);
            }
        }
        for array in arrays {
            let listed = read_ids(&self.txn, &array);
            // Whole runs at once, from the back so that the indexes hold.
            let mut end = listed.len();
            while end > 0 {
                if !doomed.contains(&listed[end - 1]) {
                    end -= 1;
                    continue;
                }
                let start = listed[..end].iter().rposition(|id| !doomed.contains(id)).map_or(0, |at| at + 1);
                array.remove_range(&mut self.txn, start as u32, (end - start) as u32);
                end = start;
            }
        }
        for id in doomed {
            self.doc.blocks.remove(&mut self.txn, id.as_str());
            self.touched.push(id);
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
        self.touch(parent);
        Ok(())
    }

    pub fn set_kind(&mut self, id: &BlockId, kind: &str) -> Result<()> {
        self.block(id)?.insert(&mut self.txn, KIND, kind);
        self.touched.push(id.clone());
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
            // Yrs cannot undo the removal of a key once a value set there
            // later was undone and the redo stack emptied, so a removed
            // attribute holds null, which reads as no value.
            None => {
                if map.get(&self.txn, &key).is_some_and(|out| !matches!(out, Out::Any(Any::Null))) {
                    map.insert(&mut self.txn, key, Any::Null);
                }
            }
        }
        self.touched.push(id.clone());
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
        if text.len(&self.txn) == 0 {
            if target.is_empty() {
                return Ok(());
            }
            self.write_inline_empty(&text, target);
            self.touched.push(id.clone());
            return Ok(());
        }
        let current = read_inline(&self.txn, &text);
        if &current == target {
            return Ok(());
        }
        if current.is_empty() {
            self.write_inline_empty(&text, target);
            self.touched.push(id.clone());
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
                Step::InsertText { at, text: chunk, marks } if self.seed_ids.is_some() => {
                    text.insert_with_attributes(&mut self.txn, at, &chunk, YAttrs::new());
                    format_one_by_one(&mut self.txn, &text, at, chunk.len() as u32, &marks);
                }
                Step::InsertAtom { at, atom, marks } if self.seed_ids.is_some() => {
                    text.insert_embed_with_attributes(&mut self.txn, at, atom_to_any(&atom), YAttrs::new());
                    format_one_by_one(&mut self.txn, &text, at, 1, &marks);
                }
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
        self.touched.push(id.clone());
        Ok(())
    }

    /// Remove every reference to the block from every child list. The
    /// cache says which lists hold one.
    fn unlink(&mut self, id: &BlockId) {
        self.flush();
        let (in_root, parents) = {
            let cache = self.doc.cache.borrow();
            if cache.is_complete_mirror() {
                match cache.parent_of(id) {
                    Some(None) => (true, Vec::new()),
                    Some(Some(parent)) => (false, vec![parent.clone()]),
                    None => (false, Vec::new()),
                }
            } else {
                let parents: Vec<BlockId> = cache
                    .raw
                    .blocks
                    .iter()
                    .filter(|(_, block)| block.children.contains(id))
                    .map(|(parent, _)| parent.clone())
                    .collect();
                (cache.raw.root.contains(id), parents)
            }
        };
        let mut arrays = Vec::new();
        if in_root {
            arrays.push(self.doc.root.clone());
            self.root_touched = true;
        }
        for parent in parents {
            if let Ok(array) = self.children(Parent::Block(&parent)) {
                arrays.push(array);
                self.touched.push(parent);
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

    /// Whether `id` is `ancestor` or sits somewhere below it in the
    /// repaired tree. The stored child lists can say otherwise after
    /// concurrent moves, and readers never see those.
    fn is_within(&mut self, id: &BlockId, ancestor: &BlockId) -> bool {
        if id == ancestor {
            return true;
        }
        let tree = self.tree();
        if let Some(found) = self.doc.cache.borrow().is_descendant(id, ancestor) {
            return found;
        }
        let Some(node) = tree.find(ancestor) else { return false };
        contains_in_slice(&node.children, id)
    }
}

fn collect_all_ids(nodes: &[Node], out: &mut IdSet) {
    for node in nodes {
        out.insert(node.id.clone());
        if !node.children.is_empty() {
            collect_all_ids(&node.children, out);
        }
    }
}

fn collect_doomed(nodes: &[Node], inside: bool, doomed: &mut IdSet) {
    for node in nodes {
        let here = inside || doomed.contains(&node.id);
        if here && inside {
            doomed.insert(node.id.clone());
        }
        if !node.children.is_empty() {
            collect_doomed(&node.children, here, doomed);
        }
    }
}

fn contains_in_slice(nodes: &[Node], id: &BlockId) -> bool {
    nodes.iter().any(|node| &node.id == id || contains_in_slice(&node.children, id))
}

fn block_text<T: ReadTxn>(txn: &T, blocks: &MapRef, id: &BlockId) -> Option<TextRef> {
    let Some(Out::YMap(map)) = blocks.get(txn, id.as_str()) else { return None };
    match map.get(txn, TEXT) {
        Some(Out::YText(text)) => Some(text),
        _ => None,
    }
}

fn read_ids<T: ReadTxn>(txn: &T, array: &ArrayRef) -> Vec<BlockId> {
    let len = array.len(txn) as usize;
    if len == 0 {
        return Vec::new();
    }
    let mut ids = Vec::with_capacity(len);
    for value in array.iter(txn) {
        if let Out::Any(Any::String(id)) = value {
            ids.push(BlockId::new(id));
        }
    }
    ids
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
    if text.len(txn) == 0 {
        return Inline::new();
    }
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

/// Yrs writes the marks of one call in the random order of a hash map. One
/// call per mark, in name order, writes the same items on every replica.
fn format_one_by_one(txn: &mut TransactionMut, text: &TextRef, at: u32, len: u32, marks: &Marks) {
    for (name, value) in marks {
        let one = Marks::from([(name.clone(), value.clone())]);
        text.format(txn, at, len, marks_to_attrs(&one));
    }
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
                if old[i].marks != new[j].marks {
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
