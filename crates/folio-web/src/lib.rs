//! The Folio core for the web view: an editor and its projection behind
//! wasm-bindgen.
//!
//! Offsets cross into JavaScript in UTF-16 code units, which is how
//! JavaScript strings and CodeMirror count. The projection counts in them
//! for the view, line by line.

use folio_editor::{
    Action, BlockCommand, Callout, Change, CompletionItem, DropPlace, Editor, EditorError, Look, Match,
    Projection, SearchOptions, Selection, Syntax, TableAction, TableAxis, Tool, TriggerKind, Unit, Update,
    decorate, note_syntax, slash_items, slash_matches,
};
use folio_markdown::{ParsedInline, atom};
use folio_model::{Affinity, BlockId, Position, StickyPosition, kind};
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

/// The slash item that asks the host for a picture.
const IMAGE_ITEM: &str = "Image";

mod checks;

/// A change to the view's text, in UTF-16 code units.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TextChange {
    pub from: usize,
    pub to: usize,
    pub insert: String,
}

/// What the view does after a call: apply the changes in order, then
/// select `anchor..head`. Offsets in UTF-16 code units.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ViewUpdate {
    pub changes: Vec<TextChange>,
    pub anchor: usize,
    pub head: usize,
}

/// A block as the view draws it: where its text is and what stands
/// around it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BlockView {
    pub from: usize,
    pub to: usize,
    pub kind: String,
    pub depth: u32,
    pub quotes: u32,
    pub level: Option<u8>,
    pub number: Option<i64>,
    pub checked: Option<bool>,
    /// The info string of a code block, which starts with its language.
    pub info: Option<String>,
    /// Where a table cell is in its table: row 0 is the head.
    pub row: Option<u32>,
    pub column: Option<u32>,
    /// The alignment of a cell's column: `l`, `c`, `r` or `-`.
    pub align: Option<char>,
    /// The block has the caret, so it shows its markers.
    pub active: bool,
    /// How many quote markers, `>`, each of its lines shows: one for each
    /// of `quoted` while it has the caret.
    pub markers: u32,
    /// The callout the block is in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callout: Option<CalloutView>,
    /// The quotes that hold the block, outermost first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub quoted: Vec<QuoteView>,
}

/// A quote that holds a block, and where in the quote the block is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct QuoteView {
    /// How many list items hold the quote.
    pub depth: u32,
    /// The quote is a callout.
    pub callout: bool,
    /// The block is the quote's first.
    pub first: bool,
    /// The block is the quote's last.
    pub last: bool,
}

/// A place a dragged block can go, as the view draws a block there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DropPlaceView {
    /// How many list items would hold the block.
    pub depth: u32,
    /// The quotes that would hold it, outermost first. `first` and `last`
    /// are always false.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub quoted: Vec<QuoteView>,
    /// A drop there moves the block. It does not where the block is
    /// already.
    pub moves: bool,
}

/// The callout a block is in, and where in it the block is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CalloutView {
    /// The type, in lower case.
    pub kind: String,
    /// `info`, `accent`, `success`, `warning`, `danger` or `neutral`.
    pub tone: &'static str,
    /// The block is the callout's first, whose first line is the title.
    pub first: bool,
    /// The block is the callout's last.
    pub last: bool,
    /// How many list items and quotes hold the callout's quote, counting
    /// the quote itself.
    pub depth: u32,
    pub quotes: u32,
}

/// How a stretch of text looks: `hidden`, `replaced`, `marker`, `span`,
/// `mark`, `atom`, or for a callout's first line `icon`, `title` and
/// `default-title`. `value` is the replacement text, the mark's name, the
/// atom's kind, the icon's Lucide name or the default title, and `attrs`
/// are an atom's or a mark's attributes, such as an image's `src` or a
/// link's `href`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DecorationView {
    pub from: usize,
    pub to: usize,
    pub look: &'static str,
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attrs: Option<BTreeMap<String, String>>,
}

/// A block the view draws as a picture or a grid instead of as lines:
/// `math`, `diagram` for a Mermaid code block, or `table`. A table runs
/// from its first cell to its last.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WidgetView {
    pub from: usize,
    pub to: usize,
    pub kind: &'static str,
    /// The caret is in it.
    pub active: bool,
    /// The callout it is in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callout: Option<CalloutView>,
    /// How many list items hold it.
    pub depth: u32,
    /// The quotes that hold it, outermost first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub quoted: Vec<QuoteView>,
}

/// A heading for an outline: its plain text, with atoms as the text they
/// show, and where its line starts in the view's text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HeadingView {
    pub level: u8,
    pub text: String,
    pub from: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct View {
    pub blocks: Vec<BlockView>,
    pub decorations: Vec<DecorationView>,
}

/// A menu's trigger at the caret: `wikilink`, `mention` or `slash`, what
/// is typed behind its marker, and the stretch a picked item replaces.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TriggerView {
    pub kind: &'static str,
    pub query: String,
    pub from: usize,
    pub to: usize,
}

/// A button of the selection toolbar, by the mark it toggles.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ToolbarButton {
    pub mark: &'static str,
    pub label: &'static str,
    /// All of the selection has the mark.
    pub active: bool,
}

/// Whether a button of the host's toolbar applies at the caret and
/// whether it is on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ToolView {
    pub enabled: bool,
    pub active: bool,
}

/// An action of a table's row or column menu: its name for
/// [`Session::table_run`] and what the menu calls it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TableItem {
    pub action: String,
    pub label: &'static str,
}

const TABLE_ACTIONS: [TableAction; 15] = [
    TableAction::InsertRowAbove,
    TableAction::InsertRowBelow,
    TableAction::MoveRowUp,
    TableAction::MoveRowDown,
    TableAction::DeleteRow,
    TableAction::InsertColumnLeft,
    TableAction::InsertColumnRight,
    TableAction::MoveColumnLeft,
    TableAction::MoveColumnRight,
    TableAction::AlignLeft,
    TableAction::AlignCenter,
    TableAction::AlignRight,
    TableAction::AlignNone,
    TableAction::DeleteColumn,
    TableAction::DeleteTable,
];

/// A selection in the view's text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SelectionView {
    pub anchor: usize,
    pub head: usize,
}

/// A stretch of the view's text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MatchView {
    pub from: usize,
    pub to: usize,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FindOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub preserve_case: bool,
}

impl From<&FindOptions> for SearchOptions {
    fn from(options: &FindOptions) -> Self {
        SearchOptions {
            case_sensitive: options.case_sensitive,
            whole_word: options.whole_word,
            regex: options.regex,
            preserve_case: options.preserve_case,
        }
    }
}

fn collect(node: &folio_model::Node, ids: &mut Vec<BlockId>) {
    ids.push(node.id.clone());
    for child in &node.children {
        collect(child, ids);
    }
}

/// What a note is read and written with, fixed when the editor is made.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SyntaxOptions {
    /// Whether `@name` is a mention: on unless set. See [`note_syntax`].
    pub mentions: Option<bool>,
}

impl SyntaxOptions {
    fn syntax(&self) -> Syntax {
        note_syntax(self.mentions.unwrap_or(true))
    }
}

/// A change of the document as a Yjs update.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SharedUpdate {
    #[serde(serialize_with = "as_bytes")]
    pub update: Vec<u8>,
    /// It came from another replica.
    pub remote: bool,
}

/// Bytes cross into JavaScript as a `Uint8Array`, not as an array.
fn as_bytes<S: serde::Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_bytes(bytes)
}

/// What an editor is made with, fixed for its life.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OpenOptions {
    pub mentions: Option<bool>,
    /// Links whose address starts with one of these hold no prose for a
    /// checker, like a link to a note.
    /// An `Option`, since JavaScript passes a field left unset as
    /// `undefined`, which is no list.
    pub unchecked_links: Option<Vec<String>>,
}

impl OpenOptions {
    fn open(self, session: impl FnOnce(Syntax) -> Session) -> Session {
        let unchecked = self.unchecked_links.unwrap_or_default();
        session(note_syntax(self.mentions.unwrap_or(true))).with_unchecked_links(unchecked)
    }
}

/// Features a host switches while a note is open. What is not set stays
/// as it is. None of them change the document or its Markdown.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Features {
    /// Draw formulas, and offer the math block.
    pub math: Option<bool>,
    /// Draw Mermaid code blocks, and offer the diagram.
    pub mermaid: Option<bool>,
    /// See [`Editor::set_auto_pair`].
    pub auto_pair: Option<bool>,
    /// See [`Editor::set_callouts`].
    pub callouts: Option<bool>,
}

/// The editor and its projection, in the units of JavaScript.
pub struct Session {
    editor: Editor,
    projection: Projection,
    /// Local edits answer with no change. Updates from other replicas
    /// still come in.
    read_only: bool,
    math: bool,
    mermaid: bool,
    /// Links whose address starts with one of these hold no prose.
    unchecked_links: Vec<String>,
    checks: checks::Checks,
}

impl Session {
    pub fn open(markdown: &str) -> Self {
        Session::open_with(markdown, Syntax::standard())
    }

    pub fn open_with(markdown: &str, syntax: Syntax) -> Self {
        Session::with_editor(Editor::open(markdown, syntax))
    }

    /// An empty replica that is about to get its content from another one.
    pub fn replica(syntax: Syntax) -> Self {
        let doc = folio_model::Doc::new(std::sync::Arc::new(folio_model::Schema::core()));
        Session::with_editor(Editor::with_syntax(doc, syntax))
    }

    fn with_editor(editor: Editor) -> Self {
        let projection = Projection::new(&editor, Unit::Utf16);
        Session {
            editor,
            projection,
            read_only: false,
            math: true,
            mermaid: true,
            unchecked_links: Vec::new(),
            checks: Default::default(),
        }
    }

    pub fn with_unchecked_links(mut self, prefixes: Vec<String>) -> Self {
        self.unchecked_links = prefixes;
        self
    }

    pub fn read_only(&self) -> bool {
        self.read_only
    }

    pub fn set_read_only(&mut self, on: bool) {
        self.read_only = on;
    }

    /// The answer to an edit refused while read-only: the selection as it
    /// is.
    fn unchanged(&self) -> ViewUpdate {
        let (anchor, head) = self.projection.selection(&self.editor);
        ViewUpdate { changes: Vec::new(), anchor, head }
    }

    /// Switch features. The view draws everything again afterwards.
    pub fn configure(&mut self, features: &Features) {
        self.math = features.math.unwrap_or(self.math);
        self.mermaid = features.mermaid.unwrap_or(self.mermaid);
        if let Some(on) = features.auto_pair {
            self.editor.set_auto_pair(on);
        }
        if let Some(on) = features.callouts {
            self.editor.set_callouts(on);
        }
    }

    /// Whether a tool is offered with the features that are on.
    fn offers(&self, tool: Tool) -> bool {
        match tool {
            Tool::MathBlock => self.math,
            Tool::Diagram => self.mermaid,
            _ => true,
        }
    }

    /// The text the view shows. It costs the whole document.
    pub fn text(&self) -> String {
        self.projection.text()
    }

    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    pub fn markdown(&self) -> String {
        self.editor.syntax().export(&self.editor.doc().tree().to_blocks())
    }

    /// The view replaced `from..to` of its text with `insert` and selected
    /// `anchor..head` in its text after that.
    pub fn input(
        &mut self,
        from: usize,
        to: usize,
        insert: &str,
        anchor: usize,
        head: usize,
    ) -> Result<ViewUpdate, String> {
        if self.read_only {
            return self.take_back(from, to, insert);
        }
        let update = self.projection.input(&mut self.editor, from, to, insert, anchor, head);
        self.answer(update)
    }

    /// Put back what the view replaced at `from..to` with `insert`.
    fn take_back(&self, from: usize, to: usize, insert: &str) -> Result<ViewUpdate, String> {
        let text: Vec<u16> = self.text().encode_utf16().collect();
        let before = text.get(from..to).ok_or_else(|| format!("no text at {from}..{to}"))?;
        let mut update = self.unchanged();
        update.changes.push(TextChange {
            from,
            to: from + insert.encode_utf16().count(),
            insert: String::from_utf16_lossy(before),
        });
        Ok(update)
    }

    pub fn select(&mut self, anchor: usize, head: usize) -> Result<ViewUpdate, String> {
        let update = self.projection.select(&mut self.editor, anchor, head);
        self.answer(update)
    }

    /// Run a command of the editor and answer with what the view changes.
    pub fn command(&mut self, name: &str) -> Result<ViewUpdate, String> {
        // Read-only, the way into the note only puts the caret at its start.
        if self.read_only && name == "open_start" {
            return self.select(0, 0);
        }
        if self.read_only && name != "select_all" {
            return Ok(self.unchanged());
        }
        let editor = &mut self.editor;
        let done = match name {
            "enter" => editor.enter(),
            "line_break" => editor.line_break(),
            "backspace" => editor.backspace(),
            "delete" => editor.delete(),
            "indent" => editor.indent(),
            "outdent" => editor.outdent(),
            "undo" => {
                editor.undo();
                Ok(())
            }
            "redo" => {
                editor.redo();
                Ok(())
            }
            "exit" => editor.exit_block(),
            "open_above" => editor.open_above(),
            "open_start" => editor.open_start(),
            "move_up" => editor.move_up(),
            "move_down" => editor.move_down(),
            "select_all" => editor.select_all(),
            "strong" | "em" | "strike" | "code" => editor.toggle_mark(name).map(|_| ()),
            _ => return Err(format!("no command {name}")),
        };
        // Without a block a command has nothing to act on.
        let done = match done {
            Err(EditorError::NoFocus) if self.editor.doc().tree().blocks.is_empty() => Ok(()),
            done => done,
        };
        self.finish(done)
    }

    /// Tick or untick the task whose line holds `at`.
    pub fn toggle_task(&mut self, at: usize) -> Result<ViewUpdate, String> {
        if self.read_only {
            return Ok(self.unchanged());
        }
        let block =
            self.block_at(at).map(|line| line.block.clone()).ok_or_else(|| format!("no block at {at}"))?;
        let done = self.editor.toggle_task(&block);
        self.finish(done)
    }

    /// Give the code block whose line holds `at` another info string.
    pub fn set_code_info(&mut self, at: usize, info: &str) -> Result<ViewUpdate, String> {
        if self.read_only {
            return Ok(self.unchanged());
        }
        let block =
            self.block_at(at).map(|line| line.block.clone()).ok_or_else(|| format!("no block at {at}"))?;
        let done = self.editor.set_code_info(&block, info);
        self.finish(done)
    }

    pub fn paste(&mut self, markdown: &str) -> Result<ViewUpdate, String> {
        if self.read_only {
            return Ok(self.unchanged());
        }
        let done = self.editor.open_empty().and_then(|()| self.editor.paste(markdown));
        self.finish(done)
    }

    /// Make the note hold `markdown` by the smallest change, so what a
    /// peer edits in a block that stays survives. It is the host's act,
    /// not the user's: undo skips it, and it works while read-only.
    pub fn replace_markdown(&mut self, markdown: &str) -> Result<ViewUpdate, String> {
        let done = self.editor.sync_markdown(markdown).map(drop);
        self.finish(done)
    }

    /// The selection as Markdown, for the clipboard.
    pub fn copy(&self) -> String {
        self.editor.selected_markdown()
    }

    pub fn state_vector(&self) -> Vec<u8> {
        self.editor.doc().state_vector()
    }

    /// What another replica with `remote_state` lacks, or everything.
    pub fn encode_update(&self, remote_state: Option<&[u8]>) -> Result<Vec<u8>, String> {
        self.editor.doc().encode_update(remote_state).map_err(|error| error.to_string())
    }

    pub fn apply_update(&mut self, update: &[u8]) -> Result<ViewUpdate, String> {
        let done = self.editor.apply_update(update).map(|_| ());
        self.finish(done)
    }

    /// Start keeping an update of every change for
    /// [`Session::take_updates`]. Whoever calls it has to take them.
    pub fn share_updates(&self) {
        self.editor.doc().share_updates();
    }

    /// What changed since the last call, as a Yjs document reports it: one
    /// update for the local changes of a call, one for what an update from
    /// another replica brought.
    pub fn take_updates(&self) -> Vec<SharedUpdate> {
        let updates = self.editor.doc().take_all_updates().into_iter();
        updates.map(|(update, remote)| SharedUpdate { update, remote }).collect()
    }

    /// The selection as places in the text, for a view that starts out.
    pub fn selection(&self) -> SelectionView {
        let (anchor, head) = self.projection.selection(&self.editor);
        SelectionView { anchor, head }
    }

    /// The blocks that meet `from..to` and how their text looks.
    pub fn view(&self, from: usize, to: usize) -> View {
        let active = self.editor.buffer().map(|buffer| buffer.block());
        let mut view = View::default();
        let lines = self.projection.lines();
        if !lines.is_empty() {
            let first = self.projection.locate(from).0;
            let mut start = self.projection.line_start(first);
            for (offset, line) in lines[first..].iter().enumerate() {
                let index = first + offset;
                let end = start + line.len;
                let next_start = end + 1;
                if end < from {
                    start = next_start;
                    continue;
                }
                if start > to {
                    break;
                }
                let is_active = active == Some(&line.block);
                let selection = is_active
                    .then(|| self.editor.buffer().map(|buffer| buffer.selection().range()))
                    .flatten();
                let info = &line.info;
                let callout = self.callout_at(index);
                view.blocks.push(BlockView {
                    from: start,
                    to: end,
                    kind: info.kind.clone(),
                    depth: info.depth,
                    quotes: info.quoted.len() as u32,
                    level: info.level,
                    number: info.number,
                    checked: info.checked,
                    info: info.info.clone(),
                    row: info.cell.as_ref().map(|cell| cell.row),
                    column: info.cell.as_ref().map(|cell| cell.column),
                    align: info.cell.as_ref().map(|cell| cell.align),
                    active: is_active,
                    markers: self.projection.quote_markers(index) as u32,
                    callout: callout.as_ref().map(|(view, _)| view.clone()),
                    quoted: self.quoted_at(index),
                });
                let parsed = self.projection.parsed(&self.editor, index);
                let mut decorations = decorate(&parsed, selection.clone());
                if !self.math {
                    // A formula shows its source, as text.
                    let formulas: Vec<_> = decorations
                        .iter()
                        .filter(|decoration| {
                            matches!(&decoration.look, Look::Atom(atom) if atom.kind == atom::MATH)
                        })
                        .map(|decoration| decoration.range.clone())
                        .collect();
                    decorations.retain(|decoration| {
                        !(formulas.contains(&decoration.range)
                            && matches!(decoration.look, Look::Atom(_) | Look::Replaced(_)))
                    });
                }
                if let Some((_, callout)) = callout.filter(|(view, _)| view.first) {
                    decorations.extend(callout.decorate(selection));
                }
                for decoration in decorations {
                    let (look, value, attrs) = match decoration.look {
                        Look::Hidden => ("hidden", None, None),
                        Look::Replaced(text) => ("replaced", Some(text), None),
                        Look::Marker => ("marker", None, None),
                        Look::Span(name) => ("span", Some(name), None),
                        Look::Mark(name, attrs) => {
                            ("mark", Some(name), Some(attrs).filter(|attrs| !attrs.is_empty()))
                        }
                        Look::Atom(atom) => ("atom", Some(atom.kind), Some(atom.attrs)),
                        Look::Icon(name) => ("icon", Some(name), None),
                        Look::Title => ("title", None, None),
                        Look::DefaultTitle(title) => ("default-title", Some(title), None),
                    };
                    view.decorations.push(DecorationView {
                        from: start + self.projection.place(index, decoration.range.start),
                        to: start + self.projection.place(index, decoration.range.end),
                        look,
                        value,
                        attrs,
                    });
                }
                start = next_start;
            }
        }
        view.decorations.extend(self.diagnostic_looks(from, to));
        view.decorations.sort_by_key(|decoration| (decoration.from, decoration.to));
        view
    }

    /// The callout a line is in, as the view draws it, and the callout.
    fn callout_at(&self, index: usize) -> Option<(CalloutView, Callout)> {
        let lines = self.projection.lines();
        let (head, callout) = self.projection.callout(&self.editor, index)?;
        let next = (index + 1 < lines.len()).then(|| self.projection.callout(&self.editor, index + 1));
        let view = CalloutView {
            kind: callout.kind.clone(),
            tone: callout.tone().name(),
            first: head == index,
            last: next.flatten().is_none_or(|(next, _)| next != head),
            depth: lines[head].info.depth,
            quotes: lines[head].info.quoted.len() as u32,
        };
        Some((view, callout))
    }

    /// The quotes that hold a line, as the view draws them.
    fn quoted_at(&self, index: usize) -> Vec<QuoteView> {
        let lines = self.projection.lines();
        let holds = |at: Option<usize>, quote: &BlockId| {
            at.and_then(|at| lines.get(at))
                .is_some_and(|line| line.info.quoted.iter().any(|other| &other.id == quote))
        };
        lines[index]
            .info
            .quoted
            .iter()
            .map(|quote| QuoteView {
                depth: quote.depth,
                callout: self.projection.callout_of(&self.editor, quote).is_some(),
                first: !holds(index.checked_sub(1), &quote.id),
                last: !holds(Some(index + 1), &quote.id),
            })
            .collect()
    }

    /// The blocks of the whole document that the view draws as widgets.
    pub fn widgets(&self) -> Vec<WidgetView> {
        let active = self.editor.buffer().map(|buffer| buffer.block());
        let mut widgets: Vec<WidgetView> = Vec::new();
        // The line each widget ends on.
        let mut ends: Vec<usize> = Vec::new();
        let mut table: Option<&BlockId> = None;
        let mut start = 0;
        for (index, line) in self.projection.lines().iter().enumerate() {
            let (from, to) = (start, start + line.len);
            start = to + 1;
            let info = &line.info;
            let kind = match info.kind.as_str() {
                kind::MATH if self.math => "math",
                kind::CODE_BLOCK
                    if self.mermaid
                        && info.info.as_deref().and_then(|info| info.split_whitespace().next())
                            == Some("mermaid") =>
                {
                    "diagram"
                }
                kind::TABLE_CELL => "table",
                _ => continue,
            };
            let is_active = active == Some(&line.block);
            let cell_of = info.cell.as_ref().map(|cell| &cell.table);
            match widgets.last_mut() {
                Some(last) if cell_of.is_some() && cell_of == table => {
                    last.to = to;
                    last.active |= is_active;
                    *ends.last_mut().unwrap() = index;
                }
                _ => {
                    let callout = self.callout_at(index).map(|(view, _)| view);
                    let (depth, quoted) = (info.depth, self.quoted_at(index));
                    widgets.push(WidgetView { from, to, kind, active: is_active, callout, depth, quoted });
                    ends.push(index);
                }
            }
            table = cell_of;
        }
        // A table's callout ends where its last cell's does. Asking once per
        // table keeps a big table from parsing the callout's title per cell.
        for (widget, end) in widgets.iter_mut().zip(ends) {
            if let Some(callout) = &mut widget.callout {
                callout.last = self.callout_at(end).is_some_and(|(view, _)| view.last);
            }
        }
        widgets
    }

    /// The headings of the document in order, where their lines start.
    pub fn headings(&self) -> Vec<HeadingView> {
        folio_editor::headings(&self.editor.doc().tree())
            .into_iter()
            .filter_map(|heading| {
                let from = self.projection.line_start(self.projection.line_of(&heading.block)?);
                Some(HeadingView { level: heading.level, text: heading.text, from })
            })
            .collect()
    }

    /// A place in the view's text for a place in a block's content.
    fn place_of(&self, block: &BlockId, offset: u32, affinity: Affinity) -> Option<usize> {
        let index = self.projection.line_of(block)?;
        let local = self.projection.parsed(&self.editor, index).map.to_buffer(offset, affinity);
        Some(self.projection.line_start(index) + self.projection.place(index, local))
    }

    /// The block whose line holds a place in the view's text.
    fn block_at(&self, at: usize) -> Option<&folio_editor::Line> {
        if self.projection.lines().is_empty() {
            return None;
        }
        let (index, _) = self.projection.locate(at);
        self.projection.lines().get(index)
    }

    /// The trigger of a menu at the caret: `[[`, `@` or `/` and what
    /// follows it, with the stretch a picked item replaces.
    pub fn trigger(&self) -> Option<TriggerView> {
        if self.read_only {
            return None;
        }
        let trigger = self.editor.trigger()?;
        let index = self.projection.line_of(self.editor.buffer()?.block())?;
        let start = self.projection.line_start(index);
        let kind = match trigger.kind {
            TriggerKind::Wikilink => "wikilink",
            TriggerKind::Mention => "mention",
            TriggerKind::Slash => "slash",
        };
        Some(TriggerView {
            kind,
            query: trigger.query,
            from: start + self.projection.place(index, trigger.start),
            to: start + self.projection.place(index, trigger.end),
        })
    }

    /// The labels of the built-in slash commands that match a query, and
    /// `Image`, which the view runs with the host's file picker.
    pub fn slash_items(&self, query: &str) -> Vec<String> {
        let mut labels: Vec<_> = self.slash_commands(query).into_iter().map(|item| item.label).collect();
        if slash_matches(IMAGE_ITEM, &["picture", "photo", "img"], query) {
            labels.push(IMAGE_ITEM.to_owned());
        }
        labels
    }

    /// The built-in slash items that the features that are on offer.
    fn slash_commands(&self, query: &str) -> Vec<CompletionItem> {
        let mut items = slash_items(query);
        items.retain(|item| match &item.action {
            Action::Command(BlockCommand::TurnInto { kind, .. }) if kind == kind::MATH => self.math,
            Action::Command(BlockCommand::Insert { attrs, .. })
                if attrs.get(folio_markdown::attr::INFO) == Some(&"mermaid".into()) =>
            {
                self.mermaid
            }
            _ => true,
        });
        items
    }

    /// Put Markdown in the place of the trigger at the caret.
    pub fn commit_trigger(&mut self, markdown: &str) -> Result<ViewUpdate, String> {
        if self.read_only {
            return Ok(self.unchanged());
        }
        let done = self.editor.commit_trigger(markdown).map(drop);
        self.finish(done)
    }

    /// Run the built-in slash command with this label on the block of the
    /// trigger.
    pub fn commit_slash(&mut self, label: &str) -> Result<ViewUpdate, String> {
        if self.read_only {
            return Ok(self.unchanged());
        }
        if label == IMAGE_ITEM {
            let done = self.editor.commit_trigger("").map(drop);
            return self.finish(done);
        }
        let command =
            self.slash_commands("").into_iter().find(|item| item.label == label).and_then(|item| match item
                .action
            {
                Action::Command(command) => Some(command),
                Action::Insert(_) => None,
            });
        let command = command.ok_or_else(|| format!("no slash command {label}"))?;
        let done = self.editor.commit_command(&command).map(drop);
        self.finish(done)
    }

    /// Close the menu until the caret leaves its trigger.
    pub fn dismiss_trigger(&mut self) {
        self.editor.dismiss_trigger();
    }

    /// The buttons of the selection toolbar, empty without a selection of
    /// text that takes marks.
    pub fn toolbar(&self) -> Vec<ToolbarButton> {
        if self.read_only {
            return Vec::new();
        }
        self.editor
            .toolbar()
            .into_iter()
            .map(|(item, active)| ToolbarButton { mark: item.mark(), label: item.label(), active })
            .collect()
    }

    /// The buttons of the host's toolbar by name.
    pub fn tools(&self) -> BTreeMap<&'static str, ToolView> {
        self.editor
            .tool_states(Tool::ALL)
            .into_iter()
            .map(|(tool, state)| {
                let enabled = state.enabled && !self.read_only && self.offers(tool);
                (tool.name(), ToolView { enabled, active: state.active })
            })
            .collect()
    }

    /// Press a button of the host's toolbar by its name.
    pub fn run_tool(&mut self, name: &str) -> Result<ViewUpdate, String> {
        if self.read_only {
            return Ok(self.unchanged());
        }
        let tool = Tool::from_name(name)
            .filter(|tool| self.offers(*tool))
            .ok_or_else(|| format!("no tool {name}"))?;
        let done = self.editor.run_tool(tool).map(drop);
        self.finish(done)
    }

    /// Run a button of the host's toolbar or a command by its name.
    pub fn run(&mut self, name: &str) -> Result<ViewUpdate, String> {
        match Tool::from_name(name) {
            Some(_) => self.run_tool(name),
            None => self.command(name),
        }
    }

    /// The address of the link at the selection or around the caret.
    pub fn link_href(&self) -> Option<String> {
        self.editor.link_href()
    }

    /// Make the selection a link to `href`, change the link at the caret,
    /// or with `None` take the link away.
    pub fn set_link(&mut self, href: Option<&str>) -> Result<ViewUpdate, String> {
        if self.read_only {
            return Ok(self.unchanged());
        }
        let done = self.editor.set_link(href).map(drop);
        self.finish(done)
    }

    fn matches(&self, query: &str, options: &FindOptions) -> Vec<Match> {
        self.editor.find(query, &options.into())
    }

    /// Where a query matches, in reading order.
    pub fn find(&self, query: &str, options: &FindOptions) -> Vec<MatchView> {
        let mut cached: Option<(usize, usize, ParsedInline)> = None;
        self.matches(query, options)
            .into_iter()
            .filter_map(|found| {
                let index = self.projection.line_of(&found.block)?;
                let (_, start, parsed) = match cached {
                    Some((cached_index, _, _)) if cached_index == index => cached.as_ref()?,
                    _ => cached.insert((
                        index,
                        self.projection.line_start(index),
                        self.projection.parsed(&self.editor, index),
                    )),
                };
                let from_local = parsed.map.to_buffer(found.range.start, Affinity::After);
                let to_local = parsed.map.to_buffer(found.range.end, Affinity::Before);
                let from = *start + self.projection.place(index, from_local);
                let to = *start + self.projection.place(index, to_local);
                Some(MatchView { from, to })
            })
            .collect()
    }

    fn nth_match(&self, query: &str, options: &FindOptions, index: usize) -> Result<Match, String> {
        self.matches(query, options).into_iter().nth(index).ok_or_else(|| format!("no match {index}"))
    }

    pub fn select_match(
        &mut self,
        query: &str,
        options: &FindOptions,
        index: usize,
    ) -> Result<ViewUpdate, String> {
        let found = self.nth_match(query, options, index)?;
        let done = self.editor.select_match(&found);
        self.finish(done)
    }

    pub fn replace_match(
        &mut self,
        query: &str,
        replacement: &str,
        options: &FindOptions,
        index: usize,
    ) -> Result<ViewUpdate, String> {
        if self.read_only {
            return Ok(self.unchanged());
        }
        let found = self.nth_match(query, options, index)?;
        let done = self.editor.replace_match(&found, query, replacement, &options.into());
        self.finish(done)
    }

    pub fn replace_all(
        &mut self,
        query: &str,
        replacement: &str,
        options: &FindOptions,
    ) -> Result<ViewUpdate, String> {
        if self.read_only {
            return Ok(self.unchanged());
        }
        let done = self.editor.replace_all(query, replacement, &options.into()).map(drop);
        self.finish(done)
    }

    /// What the menu of the row or the column with the caret offers.
    pub fn table_actions(&self, axis: &str) -> Vec<TableItem> {
        if self.read_only {
            return Vec::new();
        }
        let axis = if axis == "row" { TableAxis::Row } else { TableAxis::Column };
        self.editor
            .table_actions(axis)
            .into_iter()
            .map(|action| TableItem { action: format!("{action:?}"), label: action.label() })
            .collect()
    }

    /// Run an action of a table menu by its name.
    pub fn table_run(&mut self, action: &str) -> Result<ViewUpdate, String> {
        if self.read_only {
            return Ok(self.unchanged());
        }
        let found = TABLE_ACTIONS.into_iter().find(|known| format!("{known:?}") == action);
        let action = found.ok_or_else(|| format!("no table action {action}"))?;
        let done = self.editor.table_run(action);
        self.finish(done)
    }

    /// A number that grows with every change to the document, deletions
    /// included, which the state vector does not show.
    pub fn version(&self) -> u64 {
        self.editor.doc().version()
    }

    /// Whether there is a group of local changes to undo or redo, as the
    /// toolbar's buttons show it.
    pub fn can_undo(&self) -> bool {
        self.editor.doc().undo_depth().0 > 0
    }

    pub fn can_redo(&self) -> bool {
        self.editor.doc().undo_depth().1 > 0
    }

    /// The selection as bytes that another replica reads with
    /// [`Session::remote_selection`]. They stick to the text, so they stay
    /// true while others edit. `None` without a selection.
    pub fn presence(&self) -> Option<Vec<u8>> {
        let selection = self.editor.selection()?;
        let doc = self.editor.doc();
        let anchor = doc.stick(&selection.anchor).ok()?.encode();
        let head = doc.stick(&selection.head).ok()?.encode();
        let mut bytes = (anchor.len() as u32).to_le_bytes().to_vec();
        bytes.extend(anchor);
        bytes.extend(head);
        Some(bytes)
    }

    /// Where the selection of another replica is in the view's text, from
    /// what its [`Session::presence`] gave. `None` when its text is gone.
    pub fn remote_selection(&self, bytes: &[u8]) -> Option<SelectionView> {
        let (len, rest) = bytes.split_first_chunk::<4>()?;
        let len = u32::from_le_bytes(*len) as usize;
        let place = |bytes: &[u8]| {
            let position = self.editor.doc().resolve(&StickyPosition::decode(bytes)?)?;
            self.place_of(&position.block, position.offset, position.affinity)
        };
        let head = place(rest.get(len..)?)?;
        let anchor = place(rest.get(..len)?).unwrap_or(head);
        Some(SelectionView { anchor, head })
    }

    /// Put an image at the caret, in the place of what is selected.
    pub fn insert_image(&mut self, src: &str, alt: &str) -> Result<ViewUpdate, String> {
        if self.read_only {
            return Ok(self.unchanged());
        }
        let done = self.editor.insert_image(src, alt);
        self.finish(done)
    }

    /// Put a link to `href` that shows `text` at the caret, in the place of
    /// what is selected.
    pub fn insert_link(&mut self, href: &str, text: &str) -> Result<ViewUpdate, String> {
        if self.read_only {
            return Ok(self.unchanged());
        }
        let done = self.editor.insert_link(href, text);
        self.finish(done)
    }

    /// Move the text at `from..to`, such as a picture, to `target`, as one
    /// step for undo. A target inside the text moves nothing.
    pub fn move_text(&mut self, from: usize, to: usize, target: usize) -> Result<ViewUpdate, String> {
        if self.read_only {
            return Ok(self.unchanged());
        }
        let end = self.projection.text_len();
        if self.projection.lines().is_empty() || from > to || to > end || target > end {
            return Err(format!("no text to move at {from}..{to} to {target}"));
        }
        if (from..=to).contains(&target) {
            return self.select(target, target);
        }
        // The editor selects without the projection, which answers once
        // for the selection and the move together.
        let place = |at| self.projection.position_at(&self.editor, at);
        let (target, selection) = (place(target), Selection { anchor: place(from), head: place(to) });
        let done =
            self.editor.select(&selection).and_then(|()| self.editor.move_selection_to(&target)).map(drop);
        self.finish(done)
    }

    /// The block a handle at a place moves: the block of its line, the
    /// table of a cell, or the quote whose first line it is.
    fn movable(&self, at: usize) -> Option<BlockId> {
        if self.read_only {
            return None;
        }
        self.editor.handled_block(&self.block_at(at)?.block)
    }

    /// Where the block with a handle at a place runs in the view's text,
    /// with what is below it.
    pub fn handle(&self, at: usize) -> Option<MatchView> {
        let block = self.movable(at)?;
        let tree = self.editor.doc().tree();
        let node = tree.find(&block)?;
        let mut ids = Vec::new();
        collect(node, &mut ids);
        let lines: Vec<usize> = ids.iter().filter_map(|id| self.projection.line_of(id)).collect();
        let (first, last) = (*lines.iter().min()?, *lines.iter().max()?);
        Some(MatchView {
            from: self.projection.line_start(first),
            to: self.projection.line_start(last) + self.projection.lines()[last].len,
        })
    }

    /// Whether the block with a handle at `at` can go in front of the block
    /// at `target`, or behind it.
    pub fn can_move_block(&self, at: usize, target: usize, after: bool) -> bool {
        match (self.movable(at), self.movable(target)) {
            (Some(block), Some(target)) => self.editor.can_move_block_to(&block, &target, after),
            _ => false,
        }
    }

    pub fn move_block(&mut self, at: usize, target: usize, after: bool) -> Result<ViewUpdate, String> {
        if self.read_only {
            return Ok(self.unchanged());
        }
        let (Some(block), Some(target)) = (self.movable(at), self.movable(target)) else {
            return Err(format!("no block at {at} or {target}"));
        };
        let done = self.editor.move_block_to(&block, &target, after).map(drop);
        self.finish(done)
    }

    /// Where the block with a handle at `at` can go in the gap in front
    /// of the block at `target` or behind it, deepest first. See
    /// [`Editor::drop_places`].
    pub fn drop_places(&self, at: usize, target: usize, after: bool) -> Vec<DropPlaceView> {
        let (Some(block), Some(target)) = (self.movable(at), self.movable(target)) else {
            return Vec::new();
        };
        let places = self.editor.drop_places(&block, &target, after);
        places.iter().map(|place| self.place_view(place)).collect()
    }

    /// How a block in a place would stand: inside a list item one deeper
    /// than the item's line, inside a quote with the quotes of its lines.
    fn place_view(&self, place: &DropPlace) -> DropPlaceView {
        let lines = self.projection.lines();
        let parent = place.parent.as_ref();
        let (depth, quoted) = match parent.and_then(|parent| self.projection.line_of(parent)) {
            Some(line) => (lines[line].info.depth + 1, lines[line].info.quoted.clone()),
            None => parent
                .and_then(|parent| {
                    lines.iter().find_map(|line| {
                        let level = line.info.quoted.iter().position(|quote| &quote.id == parent)?;
                        Some((line.info.quoted[level].depth, line.info.quoted[..=level].to_vec()))
                    })
                })
                .unwrap_or_default(),
        };
        let quoted = quoted
            .iter()
            .map(|quote| QuoteView {
                depth: quote.depth,
                callout: self.projection.callout_of(&self.editor, quote).is_some(),
                first: false,
                last: false,
            })
            .collect();
        DropPlaceView { depth, quoted, moves: place.moves }
    }

    /// Move the block with a handle at `at` to the `place`th of its
    /// [`drop_places`](Self::drop_places).
    pub fn move_block_into(
        &mut self,
        at: usize,
        target: usize,
        after: bool,
        place: usize,
    ) -> Result<ViewUpdate, String> {
        if self.read_only {
            return Ok(self.unchanged());
        }
        let (Some(block), Some(target)) = (self.movable(at), self.movable(target)) else {
            return Err(format!("no block at {at} or {target}"));
        };
        let places = self.editor.drop_places(&block, &target, after);
        let place = places.get(place).ok_or_else(|| format!("no drop place {place}"))?;
        let done = self.editor.move_block_into(&block, place).map(drop);
        self.finish(done)
    }

    /// Put a paragraph with the slash menu open behind the block with a
    /// handle at `at`. See [`Editor::add_below`].
    pub fn add_below(&mut self, at: usize) -> Result<ViewUpdate, String> {
        if self.read_only {
            return Ok(self.unchanged());
        }
        let block = self.movable(at).ok_or_else(|| format!("no block at {at}"))?;
        let done = self.editor.add_below(&block);
        self.finish(done)
    }

    /// Select the text of the block whose line holds a place.
    pub fn select_block(&mut self, at: usize) -> Result<ViewUpdate, String> {
        let block =
            self.block_at(at).map(|line| line.block.clone()).ok_or_else(|| format!("no block at {at}"))?;
        let done = self
            .editor
            .focus(&Position::new(block, 0, Affinity::After))
            .and_then(|()| self.editor.select_block());
        self.finish(done)
    }

    /// Answer after the editor changed outside the view.
    fn finish(&mut self, done: Result<(), EditorError>) -> Result<ViewUpdate, String> {
        let update = self.projection.refresh(&self.editor);
        done.map_err(|error| error.to_string())?;
        Ok(convert(update))
    }

    /// An answer of the projection for the view. After an error the
    /// projection has caught up with the editor again, so the view can
    /// start over from [`Session::text`].
    fn answer(&mut self, update: Result<Update, EditorError>) -> Result<ViewUpdate, String> {
        match update {
            Ok(update) => Ok(convert(update)),
            Err(error) => {
                self.projection.refresh(&self.editor);
                Err(error.to_string())
            }
        }
    }
}

fn convert(update: Update) -> ViewUpdate {
    let changes = update
        .changes
        .into_iter()
        .map(|Change { from, to, insert }| TextChange { from, to, insert })
        .collect();
    ViewUpdate { changes, anchor: update.anchor, head: update.head }
}

/// The document `new FolioEditor(markdown)` makes, as one update that is
/// the same bytes on every machine, so replicas that seed the same note
/// apart hold one copy once they merge, and seeds of different notes
/// two. Apply it to a replica, which keeps its own random client id for
/// later edits. Needs `loadFolio` first.
#[wasm_bindgen(js_name = seedUpdate)]
pub fn seed_update(
    markdown: &str,
    #[wasm_bindgen(unchecked_optional_param_type = "{ mentions?: boolean }")] options: JsValue,
) -> Result<Vec<u8>, JsError> {
    Ok(folio_editor::seed_update(markdown, &options_from::<SyntaxOptions>(options)?.syntax()))
}

/// The editor for JavaScript.
#[wasm_bindgen]
pub struct FolioEditor(Session);

fn js<T: Serialize>(value: Result<T, String>) -> Result<JsValue, JsError> {
    let value = value.map_err(|error| JsError::new(&error))?;
    let serializer = serde_wasm_bindgen::Serializer::new().serialize_maps_as_objects(true);
    value.serialize(&serializer).map_err(|error| JsError::new(&error.to_string()))
}

fn options_from<T: Default + serde::de::DeserializeOwned>(options: JsValue) -> Result<T, JsError> {
    if options.is_undefined() || options.is_null() {
        return Ok(T::default());
    }
    serde_wasm_bindgen::from_value(options).map_err(|error| JsError::new(&error.to_string()))
}

fn find_options(options: JsValue) -> Result<FindOptions, JsError> {
    options_from(options)
}

#[wasm_bindgen]
impl FolioEditor {
    #[wasm_bindgen(constructor)]
    pub fn new(
        markdown: &str,
        #[wasm_bindgen(unchecked_optional_param_type = "{ mentions?: boolean; uncheckedLinks?: string[] }")]
        options: JsValue,
    ) -> Result<FolioEditor, JsError> {
        let options = options_from::<OpenOptions>(options)?;
        Ok(FolioEditor(options.open(|syntax| Session::open_with(markdown, syntax))))
    }

    /// An empty replica that takes its content from another one.
    pub fn replica(
        #[wasm_bindgen(unchecked_optional_param_type = "{ mentions?: boolean; uncheckedLinks?: string[] }")]
        options: JsValue,
    ) -> Result<FolioEditor, JsError> {
        Ok(FolioEditor(options_from::<OpenOptions>(options)?.open(Session::replica)))
    }

    /// Start a check of the prose that changed since its last whole check,
    /// in place of one still running. See `checks.rs`.
    #[wasm_bindgen(js_name = checkSegments)]
    pub fn check_segments(&mut self) -> Result<JsValue, JsError> {
        js(Ok(self.0.check_segments()))
    }

    /// Take in what the checkers of `run` found so far, or all of it with
    /// `done`. Answers whether `run` is still the current check.
    #[wasm_bindgen(js_name = setDiagnostics)]
    pub fn set_diagnostics(&mut self, run: u32, findings: JsValue, done: bool) -> Result<bool, JsError> {
        let findings =
            serde_wasm_bindgen::from_value(findings).map_err(|error| JsError::new(&error.to_string()))?;
        Ok(self.0.set_diagnostics(run, findings, done))
    }

    /// Check all the prose again with the next check.
    #[wasm_bindgen(js_name = forgetChecked)]
    pub fn forget_checked(&mut self) {
        self.0.forget_checked();
    }

    #[wasm_bindgen(js_name = diagnosticAt)]
    pub fn diagnostic_at(&self, at: usize) -> Result<JsValue, JsError> {
        js(Ok(self.0.diagnostic_at(at)))
    }

    #[wasm_bindgen(js_name = applyFix)]
    pub fn apply_fix(&mut self, from: usize, to: usize, replacement: &str) -> Result<JsValue, JsError> {
        js(self.0.apply_fix(from, to, replacement))
    }

    /// Switch features, see [`Features`]. The view draws everything again
    /// afterwards.
    pub fn configure(
        &mut self,
        #[wasm_bindgen(
            unchecked_param_type = "{ math?: boolean; mermaid?: boolean; autoPair?: boolean; callouts?: boolean }"
        )]
        features: JsValue,
    ) -> Result<(), JsError> {
        self.0.configure(&options_from(features)?);
        Ok(())
    }

    pub fn text(&self) -> String {
        self.0.text().to_owned()
    }

    pub fn markdown(&self) -> String {
        self.0.markdown()
    }

    #[wasm_bindgen(js_name = readOnly)]
    pub fn read_only(&self) -> bool {
        self.0.read_only()
    }

    /// Refuse local edits, or take them again. Updates from other replicas
    /// still come in.
    #[wasm_bindgen(js_name = setReadOnly)]
    pub fn set_read_only(&mut self, on: bool) {
        self.0.set_read_only(on);
    }

    pub fn input(
        &mut self,
        from: usize,
        to: usize,
        insert: &str,
        anchor: usize,
        head: usize,
    ) -> Result<JsValue, JsError> {
        js(self.0.input(from, to, insert, anchor, head))
    }

    pub fn select(&mut self, anchor: usize, head: usize) -> Result<JsValue, JsError> {
        js(self.0.select(anchor, head))
    }

    pub fn command(&mut self, name: &str) -> Result<JsValue, JsError> {
        js(self.0.command(name))
    }

    pub fn paste(&mut self, markdown: &str) -> Result<JsValue, JsError> {
        js(self.0.paste(markdown))
    }

    #[wasm_bindgen(js_name = replaceMarkdown)]
    pub fn replace_markdown(&mut self, markdown: &str) -> Result<JsValue, JsError> {
        js(self.0.replace_markdown(markdown))
    }

    #[wasm_bindgen(js_name = toggleTask)]
    pub fn toggle_task(&mut self, at: usize) -> Result<JsValue, JsError> {
        js(self.0.toggle_task(at))
    }

    #[wasm_bindgen(js_name = setCodeInfo)]
    pub fn set_code_info(&mut self, at: usize, info: &str) -> Result<JsValue, JsError> {
        js(self.0.set_code_info(at, info))
    }

    pub fn copy(&self) -> String {
        self.0.copy()
    }

    pub fn selection(&self) -> Result<JsValue, JsError> {
        js(Ok(self.0.selection()))
    }

    pub fn view(&self, from: usize, to: usize) -> Result<JsValue, JsError> {
        js(Ok(self.0.view(from, to)))
    }

    pub fn widgets(&self) -> Result<JsValue, JsError> {
        js(Ok(self.0.widgets()))
    }

    pub fn headings(&self) -> Result<JsValue, JsError> {
        js(Ok(self.0.headings()))
    }

    pub fn trigger(&self) -> Result<JsValue, JsError> {
        js(Ok(self.0.trigger()))
    }

    #[wasm_bindgen(js_name = slashItems)]
    pub fn slash_items(&self, query: &str) -> Vec<String> {
        self.0.slash_items(query)
    }

    #[wasm_bindgen(js_name = commitTrigger)]
    pub fn commit_trigger(&mut self, markdown: &str) -> Result<JsValue, JsError> {
        js(self.0.commit_trigger(markdown))
    }

    #[wasm_bindgen(js_name = commitSlash)]
    pub fn commit_slash(&mut self, label: &str) -> Result<JsValue, JsError> {
        js(self.0.commit_slash(label))
    }

    #[wasm_bindgen(js_name = dismissTrigger)]
    pub fn dismiss_trigger(&mut self) {
        self.0.dismiss_trigger();
    }

    pub fn toolbar(&self) -> Result<JsValue, JsError> {
        js(Ok(self.0.toolbar()))
    }

    pub fn tools(&self) -> Result<JsValue, JsError> {
        js(Ok(self.0.tools()))
    }

    #[wasm_bindgen(js_name = runTool)]
    pub fn run_tool(&mut self, name: &str) -> Result<JsValue, JsError> {
        js(self.0.run_tool(name))
    }

    pub fn run(&mut self, name: &str) -> Result<JsValue, JsError> {
        js(self.0.run(name))
    }

    #[wasm_bindgen(js_name = linkHref)]
    pub fn link_href(&self) -> Option<String> {
        self.0.link_href()
    }

    #[wasm_bindgen(js_name = setLink)]
    pub fn set_link(&mut self, href: Option<String>) -> Result<JsValue, JsError> {
        js(self.0.set_link(href.as_deref()))
    }

    pub fn find(&self, query: &str, options: JsValue) -> Result<JsValue, JsError> {
        js(Ok(self.0.find(query, &find_options(options)?)))
    }

    #[wasm_bindgen(js_name = selectMatch)]
    pub fn select_match(&mut self, query: &str, options: JsValue, index: usize) -> Result<JsValue, JsError> {
        let options = find_options(options)?;
        js(self.0.select_match(query, &options, index))
    }

    #[wasm_bindgen(js_name = replaceMatch)]
    pub fn replace_match(
        &mut self,
        query: &str,
        replacement: &str,
        options: JsValue,
        index: usize,
    ) -> Result<JsValue, JsError> {
        let options = find_options(options)?;
        js(self.0.replace_match(query, replacement, &options, index))
    }

    #[wasm_bindgen(js_name = replaceAll)]
    pub fn replace_all(
        &mut self,
        query: &str,
        replacement: &str,
        options: JsValue,
    ) -> Result<JsValue, JsError> {
        let options = find_options(options)?;
        js(self.0.replace_all(query, replacement, &options))
    }

    #[wasm_bindgen(js_name = tableActions)]
    pub fn table_actions(&self, axis: &str) -> Result<JsValue, JsError> {
        js(Ok(self.0.table_actions(axis)))
    }

    #[wasm_bindgen(js_name = tableRun)]
    pub fn table_run(&mut self, action: &str) -> Result<JsValue, JsError> {
        js(self.0.table_run(action))
    }

    pub fn presence(&self) -> Option<Vec<u8>> {
        self.0.presence()
    }

    /// See [`Session::version`]. A double holds it exactly for as many
    /// changes as a note will see.
    pub fn version(&self) -> f64 {
        self.0.version() as f64
    }

    #[wasm_bindgen(js_name = canUndo)]
    pub fn can_undo(&self) -> bool {
        self.0.can_undo()
    }

    #[wasm_bindgen(js_name = canRedo)]
    pub fn can_redo(&self) -> bool {
        self.0.can_redo()
    }

    #[wasm_bindgen(js_name = remoteSelection)]
    pub fn remote_selection(&self, bytes: &[u8]) -> Result<JsValue, JsError> {
        js(Ok(self.0.remote_selection(bytes)))
    }

    #[wasm_bindgen(js_name = insertImage)]
    pub fn insert_image(&mut self, src: &str, alt: &str) -> Result<JsValue, JsError> {
        js(self.0.insert_image(src, alt))
    }

    #[wasm_bindgen(js_name = insertLink)]
    pub fn insert_link(&mut self, href: &str, text: &str) -> Result<JsValue, JsError> {
        js(self.0.insert_link(href, text))
    }

    #[wasm_bindgen(js_name = moveText)]
    pub fn move_text(&mut self, from: usize, to: usize, target: usize) -> Result<JsValue, JsError> {
        js(self.0.move_text(from, to, target))
    }

    pub fn handle(&self, at: usize) -> Result<JsValue, JsError> {
        js(Ok(self.0.handle(at)))
    }

    #[wasm_bindgen(js_name = canMoveBlock)]
    pub fn can_move_block(&self, at: usize, target: usize, after: bool) -> bool {
        self.0.can_move_block(at, target, after)
    }

    #[wasm_bindgen(js_name = moveBlock)]
    pub fn move_block(&mut self, at: usize, target: usize, after: bool) -> Result<JsValue, JsError> {
        js(self.0.move_block(at, target, after))
    }

    #[wasm_bindgen(js_name = dropPlaces)]
    pub fn drop_places(&self, at: usize, target: usize, after: bool) -> Result<JsValue, JsError> {
        js(Ok(self.0.drop_places(at, target, after)))
    }

    #[wasm_bindgen(js_name = moveBlockInto)]
    pub fn move_block_into(
        &mut self,
        at: usize,
        target: usize,
        after: bool,
        place: usize,
    ) -> Result<JsValue, JsError> {
        js(self.0.move_block_into(at, target, after, place))
    }

    #[wasm_bindgen(js_name = addBelow)]
    pub fn add_below(&mut self, at: usize) -> Result<JsValue, JsError> {
        js(self.0.add_below(at))
    }

    #[wasm_bindgen(js_name = selectBlock)]
    pub fn select_block(&mut self, at: usize) -> Result<JsValue, JsError> {
        js(self.0.select_block(at))
    }

    #[wasm_bindgen(js_name = stateVector)]
    pub fn state_vector(&self) -> Vec<u8> {
        self.0.state_vector()
    }

    #[wasm_bindgen(js_name = encodeUpdate)]
    pub fn encode_update(&self, remote_state: Option<Vec<u8>>) -> Result<Vec<u8>, JsError> {
        self.0.encode_update(remote_state.as_deref()).map_err(|error| JsError::new(&error))
    }

    #[wasm_bindgen(js_name = applyUpdate)]
    pub fn apply_update(&mut self, update: &[u8]) -> Result<JsValue, JsError> {
        js(self.0.apply_update(update))
    }

    #[wasm_bindgen(js_name = shareUpdates)]
    pub fn share_updates(&self) {
        self.0.share_updates();
    }

    #[wasm_bindgen(js_name = takeUpdates, unchecked_return_type = "{ update: Uint8Array; remote: boolean }[]")]
    pub fn take_updates(&self) -> Result<JsValue, JsError> {
        js(Ok(self.0.take_updates()))
    }

    /// Whether the view's text is the projection's. The view checks this
    /// in development after every step.
    pub fn holds(&self, text: &str) -> bool {
        self.0.text() == text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_after_an_emoji_types_in_units() {
        let mut session = Session::open("😀 a");
        let update = session.select(4, 4).unwrap();
        assert_eq!((update.anchor, update.head), (4, 4));
        let update = session.input(4, 4, "b", 5, 5).unwrap();
        assert_eq!(update, ViewUpdate { changes: vec![], anchor: 5, head: 5 });
        assert_eq!(session.text(), "😀 ab");
        assert_eq!(session.markdown(), "😀 ab\n");
    }

    #[test]
    fn the_view_names_blocks_and_looks() {
        let mut session = Session::open("# Title\n\n- a **b**");
        session.select(2, 2).unwrap();
        let view = session.view(0, session.text().encode_utf16().count());
        let kinds: Vec<_> = view.blocks.iter().map(|block| (block.kind.as_str(), block.active)).collect();
        assert_eq!(kinds, [("heading", true), ("list_item", false)]);
        let looks: Vec<_> = view.decorations.iter().map(|decoration| decoration.look).collect();
        assert_eq!(looks, ["marker", "hidden", "mark", "hidden"]);
    }

    #[test]
    fn the_view_draws_a_callout_over_the_blocks_of_its_quote() {
        let mut session = Session::open("> [!WARNING]- Mind\n> body\n>\n> more\n\nafter");
        session.select(27, 27).unwrap();
        let view = session.view(0, session.text().encode_utf16().count());
        let callouts: Vec<_> = view
            .blocks
            .iter()
            .map(|block| block.callout.as_ref().map(|callout| (callout.tone, callout.first, callout.last)))
            .collect();
        assert_eq!(callouts, [Some(("warning", true, false)), Some(("warning", false, true)), None]);
        let looks = |view: &View| {
            view.decorations
                .iter()
                .map(|decoration| (decoration.from, decoration.to, decoration.look, decoration.value.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            looks(&view),
            [(0, 11, "icon", Some("triangle-alert".to_owned())), (11, 16, "title", None)]
        );
        // At the caret the marker shows, and in the body it hides again.
        session.select(2, 2).unwrap();
        assert_eq!(looks(&session.view(0, 20))[0], (0, 11, "marker", None));
        session.select(19, 19).unwrap();
        assert_eq!(looks(&session.view(0, 20))[0].2, "icon");

        // A block drawn as a widget is part of the callout too.
        let session = Session::open("> [!tip]\n>\n> $$\n> x\n> $$\n\nafter");
        let callouts: Vec<_> = session
            .widgets()
            .into_iter()
            .map(|widget| widget.callout.map(|callout| (callout.tone, callout.first, callout.last)))
            .collect();
        assert_eq!(callouts, [Some(("accent", false, true))]);
    }

    #[test]
    fn the_view_draws_a_bar_for_each_quote_that_holds_a_block() {
        let session =
            Session::open("> a\n> > b\n>\n> | x |\n> |---|\n> | y |\n\n> d\n\n- item\n  > e\n\n> - f");
        let view = session.view(0, session.text().encode_utf16().count());
        let bars: Vec<Vec<_>> = view
            .blocks
            .iter()
            .map(|block| block.quoted.iter().map(|quote| (quote.depth, quote.first, quote.last)).collect())
            .collect();
        let whole = (0, true, true);
        assert_eq!(
            bars,
            [
                vec![(0, true, false)],
                vec![(0, false, false), whole],
                // The cells of the table.
                vec![(0, false, false)],
                vec![(0, false, true)],
                // A quote of its own after a blank line.
                vec![whole],
                vec![],
                // In a list item, the quote stands at the item's text.
                vec![(1, true, true)],
                vec![whole],
            ]
        );
        let widgets: Vec<_> = session
            .widgets()
            .into_iter()
            .map(|widget| (widget.kind, widget.depth, widget.quoted.len()))
            .collect();
        assert_eq!(widgets, [("table", 0, 1)]);

        // A callout is told apart from the quotes around and inside it.
        let mut session =
            Session::open("> [!warning] W\n> > inner\n\n> outer\n> > [!tip]\n> > - item\n> >   > deep");
        let callouts = |session: &Session| {
            let view = session.view(0, session.text().encode_utf16().count());
            view.blocks
                .iter()
                .map(|block| block.quoted.iter().map(|quote| (quote.depth, quote.callout)).collect())
                .collect::<Vec<Vec<_>>>()
        };
        assert_eq!(
            callouts(&session),
            [
                vec![(0, true)],
                vec![(0, true), (0, false)],
                vec![(0, false)],
                vec![(0, false), (0, true)],
                vec![(0, false), (0, true)],
                vec![(0, false), (0, true), (1, false)],
            ]
        );
        session.configure(&Features { callouts: Some(false), ..Features::default() });
        assert!(callouts(&session).iter().flatten().all(|(_, callout)| !callout));
    }

    #[test]
    fn headings_start_where_their_line_does() {
        let mut session = Session::open("😀\n\n## A [[Note]]\n\n> # B");
        let headings = |session: &Session| {
            session.headings().into_iter().map(|h| (h.level, h.text, h.from)).collect::<Vec<_>>()
        };
        assert_eq!(headings(&session), [(2, "A Note".to_owned(), 3), (1, "B".to_owned(), 17)]);
        session.input(0, 0, "x", 1, 1).unwrap();
        assert_eq!(headings(&session)[1].2, 18);
    }

    #[test]
    fn the_view_tells_code_cells_and_atoms_apart() {
        let session =
            Session::open("```rust\nfn a() {}\n```\n\n| a | b |\n|:-|-:|\n| c | d |\n\n![alt](pic.png)");
        let view = session.view(0, session.text().encode_utf16().count());
        assert_eq!(view.blocks[0].info.as_deref(), Some("rust"));
        let cells: Vec<_> =
            view.blocks[1..5].iter().map(|block| (block.row, block.column, block.align)).collect();
        assert_eq!(cells[1], (Some(0), Some(1), Some('r')));
        assert_eq!(cells[2], (Some(1), Some(0), Some('l')));
        let image = view.decorations.iter().find(|decoration| decoration.look == "atom").unwrap();
        assert_eq!(image.attrs.as_ref().unwrap()["src"], "pic.png");
        let session = Session::open("[a](x)");
        let link =
            session.view(0, 1).decorations.into_iter().find(|decoration| decoration.look == "mark").unwrap();
        assert_eq!(link.attrs.unwrap()["href"], "x");
    }

    #[test]
    fn a_code_block_takes_another_language_in_one_undo() {
        let mut session = Session::open("a\n\n```rust\nfn a() {}\n```");
        session.select(4, 4).unwrap();
        session.set_code_info(2, "  py`thon\n").unwrap();
        assert_eq!(session.markdown(), "a\n\n```python\nfn a() {}\n```\n");
        // The fence of the block with the caret says so too.
        assert_eq!(session.text(), "a\n```python\nfn a() {}\n```");
        session.set_code_info(4, "").unwrap();
        assert_eq!(session.markdown(), "a\n\n```\nfn a() {}\n```\n");
        session.command("undo").unwrap();
        assert_eq!(session.markdown(), "a\n\n```python\nfn a() {}\n```\n");
        session.set_code_info(0, "rust").unwrap();
        assert_eq!(session.markdown(), "a\n\n```python\nfn a() {}\n```\n");
    }

    #[test]
    fn math_diagrams_and_tables_are_widgets() {
        let mut session = Session::open(
            "$$\nx\n$$\n\n```mermaid\ngraph LR\n```\n\n| a | b |\n|-|-|\n| c | d |\n\n| e |\n|-|\n\nend",
        );
        session.select(0, 0).unwrap();
        let widgets: Vec<_> = session
            .widgets()
            .into_iter()
            .map(|widget| (widget.from, widget.to, widget.kind, widget.active))
            .collect();
        assert_eq!(
            widgets,
            [
                // With its fences, since it has the caret.
                (0, 7, "math", true),
                (8, 16, "diagram", false),
                (17, 24, "table", false),
                (25, 26, "table", false)
            ]
        );
    }

    #[test]
    fn math_and_diagrams_off_draw_their_source_and_keep_the_file() {
        let markdown = "see $y$\n\n$$\nx\n$$\n\n```mermaid\ngraph LR\n```\n\nend\n";
        let mut session = Session::open(markdown);
        session.configure(&Features { math: Some(false), mermaid: Some(false), ..Features::default() });
        let atoms = session
            .view(0, usize::MAX)
            .decorations
            .into_iter()
            .filter(|decoration| matches!(decoration.look, "atom" | "replaced"));
        assert_eq!(atoms.count(), 0);
        assert!(session.widgets().is_empty());
        assert!(session.slash_items("math").is_empty());
        assert!(session.slash_items("mermaid").is_empty());
        let tools = session.tools();
        assert!(!tools["math_block"].enabled && !tools["diagram"].enabled);
        assert!(session.run_tool("math_block").is_err());
        assert_eq!(session.markdown(), markdown);
        // The formula is still an atom, which the next view that draws math
        // draws.
        session.configure(&Features { math: Some(true), ..Features::default() });
        assert_eq!(session.widgets().len(), 1);
        assert_eq!(session.slash_items("math"), ["Math block"]);
        session.configure(&Features { mermaid: Some(true), ..Features::default() });
        assert_eq!(session.slash_items("mermaid"), ["Mermaid diagram"]);
    }

    #[test]
    fn a_slash_trigger_runs_a_command_and_a_wikilink_takes_markdown() {
        let mut session = Session::open("a\n\n/h");
        session.select(4, 4).unwrap();
        let trigger = session.trigger().unwrap();
        assert_eq!((trigger.kind, trigger.query.as_str(), trigger.from, trigger.to), ("slash", "h", 2, 4));
        assert!(session.slash_items("h").contains(&"Heading 2".to_owned()));
        session.commit_slash("Heading 2").unwrap();
        assert_eq!(session.markdown(), "a\n\n##\n");

        // The host picks the picture: the core only takes the trigger away.
        let mut session = Session::open("a\n\n/pic");
        session.select(6, 6).unwrap();
        assert_eq!(session.slash_items("pic"), ["Image"]);
        assert!(session.slash_items("").contains(&"Image".to_owned()));
        session.commit_slash("Image").unwrap();
        session.insert_image("p.png", "").unwrap();
        assert_eq!(session.markdown(), "a\n\n![](p.png)\n");

        let mut session = Session::open("see [[No");
        session.select(8, 8).unwrap();
        assert_eq!(session.trigger().map(|trigger| trigger.kind), Some("wikilink"));
        session.commit_trigger("[[Note]]").unwrap();
        assert_eq!(session.markdown(), "see [[Note]]\n");
        session.dismiss_trigger();
    }

    #[test]
    fn find_answers_places_in_the_view_and_replaces() {
        let mut session = Session::open("a **cat**\n\nno cat here");
        session.select(0, 0).unwrap();
        let matches = session.find("cat", &FindOptions::default());
        assert_eq!(matches, [MatchView { from: 4, to: 7 }, MatchView { from: 13, to: 16 }]);
        let update = session.select_match("cat", &FindOptions::default(), 1).unwrap();
        assert_eq!((update.anchor, update.head), (13, 16));
        session.replace_all("cat", "dog", &FindOptions::default()).unwrap();
        assert_eq!(session.markdown(), "a **dog**\n\nno dog here\n");
    }

    #[test]
    fn the_toolbar_and_links_follow_the_selection() {
        let mut session = Session::open("a b\n\nc");
        session.select(0, 1).unwrap();
        let toolbar = session.toolbar();
        assert_eq!(
            toolbar.iter().map(|button| button.mark).collect::<Vec<_>>(),
            ["strong", "em", "strike", "code", "link"]
        );
        session.set_link(Some("https://example.com")).unwrap();
        assert_eq!(session.markdown(), "[a](https://example.com) b\n\nc\n");
        assert_eq!(session.link_href().as_deref(), Some("https://example.com"));
    }

    #[test]
    fn a_handle_moves_a_block_with_what_is_below_it() {
        let mut session = Session::open("- a\n  - b\n\nc\n\n| x |\n|-|\n| y |");
        assert_eq!(session.handle(0), Some(MatchView { from: 0, to: 3 }));
        assert_eq!(session.handle(9), Some(MatchView { from: 6, to: 9 }), "a cell moves its table");
        assert!(session.can_move_block(0, 4, true));
        session.move_block(0, 4, true).unwrap();
        assert_eq!(session.markdown(), "c\n\n- a\n  - b\n\n| x |\n| --- |\n| y |\n");
        session.select_block(0).unwrap();
        assert_eq!(session.copy(), "c");

        // The first line of a quote moves the quote, a later one itself.
        let session = Session::open("> q\n>\n> r\n\ns");
        assert_eq!(session.text(), "q\nr\ns");
        assert_eq!(session.handle(0), Some(MatchView { from: 0, to: 3 }));
        assert_eq!(session.handle(2), Some(MatchView { from: 2, to: 3 }));

        // A drop goes as deep as the pointer says, and the view learns how
        // a block would stand there.
        let mut session = Session::open("- a\n  > b\n\nc");
        assert_eq!(session.text(), "a\nb\nc");
        let places = session.drop_places(4, 4, false);
        let quote = QuoteView { depth: 1, callout: false, first: false, last: false };
        assert_eq!(
            places.iter().map(|place| (place.depth, place.quoted.clone(), place.moves)).collect::<Vec<_>>(),
            [(1, vec![quote], true), (1, vec![], true), (0, vec![], false)]
        );
        session.move_block_into(4, 4, false, 0).unwrap();
        assert_eq!(session.markdown(), "- a\n\n  > b\n  >\n  > c\n");

        let mut session = Session::open("a\n\nb");
        session.add_below(0).unwrap();
        assert_eq!(session.text(), "a\n/\nb");
        assert_eq!((session.selection().anchor, session.selection().head), (3, 3));
    }

    #[test]
    fn a_picture_moves_by_places_in_the_view() {
        let mut session = Session::open("a ![cat](cat.png) b\n\nc");
        session.select(session.text().encode_utf16().count(), session.text().encode_utf16().count()).unwrap();
        // Away from the caret the image is its source in the view's text.
        assert_eq!(session.text(), "a ![cat](cat.png) b\nc");
        session.move_text(2, 17, 21).unwrap();
        assert_eq!(session.markdown(), "a  b\n\nc![cat](cat.png)\n");
        session.insert_image("dog.png", "dog").unwrap();
        assert_eq!(session.markdown(), "a  b\n\nc![cat](cat.png)![dog](dog.png)\n");
    }

    #[test]
    fn a_table_menu_names_its_actions_and_runs_them() {
        let mut session = Session::open("| a | b |\n|-|-|\n| c | d |");
        session.select(4, 4).unwrap();
        let items = session.table_actions("row");
        assert!(items.iter().any(|item| item.action == "InsertRowBelow" && item.label == "Insert row below"));
        session.table_run("InsertRowBelow").unwrap();
        assert_eq!(session.markdown(), "| a | b |\n| --- | --- |\n| c | d |\n|  |  |\n");
        assert!(session.table_run("Nonsense").is_err());
    }

    #[test]
    fn a_selection_travels_to_another_replica_and_follows_its_text() {
        let mut a = Session::open("hello world\n\nnext");
        let mut b = Session::replica(Syntax::standard());
        b.apply_update(&a.encode_update(None).unwrap()).unwrap();
        a.select(6, 11).unwrap();
        let presence = a.presence().unwrap();
        assert_eq!(b.remote_selection(&presence), Some(SelectionView { anchor: 6, head: 11 }));
        b.select(0, 0).unwrap();
        b.input(0, 0, ">> ", 3, 3).unwrap();
        assert_eq!(b.remote_selection(&presence), Some(SelectionView { anchor: 9, head: 14 }));
        assert_eq!(b.remote_selection(&[0, 1]), None);
    }

    /// A view's text after it applied every answer since it held the
    /// session's text.
    fn follow(text: &mut String, update: &ViewUpdate) {
        for change in &update.changes {
            let from = Unit::Utf16.to_byte(text, change.from);
            let to = Unit::Utf16.to_byte(text, change.to);
            text.replace_range(from..to, &change.insert);
        }
    }

    #[test]
    fn a_move_answers_with_everything_the_view_has_to_change() {
        let mut session = Session::open("a\n\n![cat](cat.png) b");
        let mut view = session.text();
        follow(&mut view, &session.select(1, 1).unwrap());
        follow(&mut view, &session.input(1, 1, "&amp;", 6, 6).unwrap());
        view = session.text();
        let update = session.move_text(7, 22, 0).unwrap();
        follow(&mut view, &update);
        assert_eq!(view, session.text());
    }

    #[test]
    fn a_move_out_of_the_text_moves_nothing() {
        let mut session = Session::open("abcdef");
        assert!(session.move_text(1, 99, 0).is_err());
        assert_eq!(session.markdown(), "abcdef\n");
    }

    #[test]
    fn a_replica_without_content_has_no_handles() {
        let session = Session::replica(Syntax::standard());
        assert_eq!(session.handle(0), None);
        assert!(!session.can_move_block(0, 0, false));
    }

    #[test]
    fn a_task_ticks_by_a_place_in_its_text() {
        let mut session = Session::open("a\n\n- [ ] b");
        session.toggle_task(3).unwrap();
        assert_eq!(session.markdown(), "a\n\n- [x] b\n");
    }

    fn meet(a: &mut Session, b: &mut Session) {
        let to_b = a.encode_update(Some(&b.state_vector())).unwrap();
        let to_a = b.encode_update(Some(&a.state_vector())).unwrap();
        b.apply_update(&to_b).unwrap();
        a.apply_update(&to_a).unwrap();
    }

    #[test]
    fn a_note_without_blocks_shows_an_empty_line_and_writes_it_on_the_first_key() {
        let mut a = Session::open("1. first\n2. second");
        let mut b = Session::replica(Syntax::standard());
        b.apply_update(&a.encode_update(None).unwrap()).unwrap();
        a.move_block(0, 6, true).unwrap();
        b.input(0, 6, "", 0, 0).unwrap();
        a.input(0, 7, "", 0, 0).unwrap();
        meet(&mut a, &mut b);
        for session in [&mut a, &mut b] {
            assert_eq!((session.markdown().as_str(), session.text().as_str()), ("", ""));
            assert_eq!(session.select(0, 0).unwrap(), ViewUpdate { changes: vec![], anchor: 0, head: 0 });
            session.command("enter").unwrap();
            session.command("strong").unwrap();
            assert_eq!(session.markdown(), "");
        }
        a.input(0, 0, "x", 1, 1).unwrap();
        b.paste("y").unwrap();
        assert_eq!((a.markdown().as_str(), a.text().as_str()), ("x\n", "x"));
        assert_eq!((b.markdown().as_str(), b.text().as_str()), ("y\n", "y"));
        meet(&mut a, &mut b);
        assert_eq!(a.markdown(), b.markdown());
    }

    #[test]
    fn a_replica_without_content_takes_commands_and_does_nothing() {
        let mut session = Session::replica(Syntax::standard());
        session.command("enter").unwrap();
        session.command("backspace").unwrap();
        assert_eq!(session.markdown(), "");
    }

    const READ_ONLY_NOTE: &str = "- [ ] task\n- two\n  - three\n\nsome text\n\n/h\n\nsee [[No\n\n```rust\nfn a() {}\n```\n\n| a | b |\n|-|-|\n| c | d |";

    /// Where `needle` starts in the view's text, which is ASCII here.
    fn at(session: &Session, needle: &str) -> usize {
        let text = session.text();
        text.find(needle).unwrap_or_else(|| panic!("no {needle:?} in {text:?}"))
    }

    fn select_at(session: &mut Session, needle: &str, offset: usize) {
        let place = at(session, needle) + offset;
        session.select(place, place).unwrap();
    }

    #[test]
    fn a_read_only_session_refuses_every_local_edit() {
        type Op = Box<dyn Fn(&mut Session) -> Result<ViewUpdate, String>>;
        let mut ops: Vec<(&str, Op)> = vec![
            ("paste", Box::new(|s| s.paste("more"))),
            ("toggle_task", Box::new(|s| s.toggle_task(at(s, "task")))),
            ("set_code_info", Box::new(|s| s.set_code_info(at(s, "fn a"), "python"))),
            (
                "commit_trigger",
                Box::new(|s| {
                    select_at(s, "[[No", 4);
                    s.commit_trigger("[[Note]]")
                }),
            ),
            (
                "commit_slash",
                Box::new(|s| {
                    select_at(s, "/h", 2);
                    s.commit_slash("Heading 2")
                }),
            ),
            ("run_tool", Box::new(|s| s.run_tool("heading_1"))),
            (
                "set_link",
                Box::new(|s| {
                    let from = at(s, "some");
                    s.select(from, from + 4).unwrap();
                    s.set_link(Some("https://example.com"))
                }),
            ),
            ("replace_match", Box::new(|s| s.replace_match("some", "other", &FindOptions::default(), 0))),
            ("replace_all", Box::new(|s| s.replace_all("some", "other", &FindOptions::default()))),
            (
                "table_run",
                Box::new(|s| {
                    select_at(s, "c\nd", 0);
                    s.table_run("InsertRowBelow")
                }),
            ),
            ("insert_image", Box::new(|s| s.insert_image("cat.png", "cat"))),
            ("move_text", Box::new(|s| s.move_text(at(s, "some"), at(s, "some") + 4, at(s, "see")))),
            ("move_block", Box::new(|s| s.move_block(at(s, "some"), at(s, "see"), true))),
            ("run a tool", Box::new(|s| s.run("heading_1"))),
            ("run a command", Box::new(|s| s.run("enter"))),
        ];
        for name in [
            "enter",
            "backspace",
            "delete",
            "undo",
            "redo",
            "exit",
            "open_above",
            "open_start",
            "move_up",
            "move_down",
            "strong",
            "em",
            "strike",
            "code",
        ] {
            ops.push((name, Box::new(move |s| s.command(name))));
        }
        for (name, item) in [("indent", "two"), ("outdent", "three")] {
            ops.push((
                name,
                Box::new(move |s| {
                    select_at(s, item, 0);
                    s.command(name)
                }),
            ));
        }
        let setup = || {
            let mut session = Session::open(READ_ONLY_NOTE);
            // Something to undo and something to redo.
            let end = at(&session, "some text") + 9;
            session.select(end, end).unwrap();
            session.input(end, end, "!", end + 1, end + 1).unwrap();
            session.paste("?").unwrap();
            session.command("undo").unwrap();
            select_at(&mut session, "some", 2);
            session
        };
        for (name, op) in &ops {
            let mut session = setup();
            let version = session.version();
            op(&mut session).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_ne!(session.version(), version, "{name} changes nothing when writable");
            let mut session = setup();
            session.set_read_only(true);
            let (markdown, version, text) = (session.markdown(), session.version(), session.text());
            let update = op(&mut session).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(update.changes.is_empty(), "{name} answered with changes");
            assert_eq!(session.markdown(), markdown, "{name} changed the note");
            assert_eq!(session.version(), version, "{name} changed the document");
            assert_eq!(session.text(), text, "{name} changed the view's text");
        }
        // The way into the note still puts the caret at its start.
        let mut session = setup();
        session.set_read_only(true);
        let update = session.command("open_start").unwrap();
        assert_eq!((update.anchor, update.head), (0, 0));
    }

    #[test]
    fn a_read_only_session_takes_back_what_the_view_typed() {
        let mut session = Session::open("some text");
        session.select(2, 2).unwrap();
        session.set_read_only(true);
        // The view replaced "ome" with "x" already.
        let update = session.input(1, 4, "x", 2, 2).unwrap();
        assert_eq!(
            update,
            ViewUpdate {
                changes: vec![TextChange { from: 1, to: 2, insert: "ome".to_owned() }],
                anchor: 2,
                head: 2
            }
        );
        assert_eq!(session.markdown(), "some text\n");
    }

    #[test]
    fn a_read_only_session_offers_nothing_that_edits() {
        let mut session = Session::open(READ_ONLY_NOTE);
        let from = at(&session, "some");
        session.select(from, from + 4).unwrap();
        session.set_read_only(true);
        assert!(session.read_only());
        assert!(session.toolbar().is_empty());
        assert!(session.tools().values().all(|tool| !tool.enabled));
        assert_eq!(session.handle(from), None);
        assert!(!session.can_move_block(from, at(&session, "see"), true));
        select_at(&mut session, "[[No", 4);
        assert!(session.trigger().is_none());
        select_at(&mut session, "c\nd", 0);
        assert!(session.table_actions("row").is_empty());
        assert_eq!(session.find("some", &FindOptions::default()).len(), 1);
        session.select_match("some", &FindOptions::default(), 0).unwrap();
        assert_eq!(session.copy(), "some");

        session.set_read_only(false);
        select_at(&mut session, "c\nd", 0);
        assert!(!session.table_actions("row").is_empty());
    }

    #[test]
    fn a_replace_works_while_read_only_and_undo_passes_it_by() {
        let mut session = Session::open("one\n\ntwo");
        session.select(3, 3).unwrap();
        session.input(3, 3, "!", 4, 4).unwrap();
        session.set_read_only(true);
        let version = session.version();
        let update = session.replace_markdown("one!\n\nthree").unwrap();
        assert_ne!(session.version(), version);
        assert_eq!(update.changes, [TextChange { from: 6, to: 8, insert: "hree".to_owned() }]);
        assert_eq!((update.anchor, update.head), (4, 4));
        session.set_read_only(false);
        // Undo takes back what the user typed, not the replace.
        session.command("undo").unwrap();
        assert_eq!(session.markdown(), "one\n\nthree\n");
        session.command("undo").unwrap();
        assert_eq!(session.markdown(), "one\n\nthree\n");
    }

    #[test]
    fn run_takes_the_names_of_tools_and_commands() {
        let mut session = Session::open("one");
        session.select(0, 3).unwrap();
        session.run("strong").unwrap();
        session.run("heading_2").unwrap();
        assert_eq!(session.markdown(), "## **one**\n");
        session.run("select_all").unwrap();
        session.run("undo").unwrap();
        assert_eq!(session.markdown(), "**one**\n");
        assert!(session.run("nothing").is_err());
    }

    #[test]
    fn a_read_only_session_takes_updates_from_others() {
        let mut a = Session::open("one");
        let mut b = Session::replica(Syntax::standard());
        b.apply_update(&a.encode_update(None).unwrap()).unwrap();
        b.set_read_only(true);
        a.input(3, 3, "!", 4, 4).unwrap();
        b.apply_update(&a.encode_update(Some(&b.state_vector())).unwrap()).unwrap();
        assert_eq!(b.markdown(), "one!\n");
    }

    #[test]
    fn two_sessions_meet_through_updates() {
        let mut a = Session::open("one");
        let mut b = Session::replica(Syntax::standard());
        b.apply_update(&a.encode_update(None).unwrap()).unwrap();
        assert_eq!(b.text(), "one");
        a.input(3, 3, "!", 4, 4).unwrap();
        let update = b.apply_update(&a.encode_update(Some(&b.state_vector())).unwrap()).unwrap();
        assert_eq!(update.changes, [TextChange { from: 3, to: 3, insert: "!".to_owned() }]);
        assert_eq!(b.text(), "one!");
    }

    #[test]
    fn find_handles_multiple_matches_per_block_with_marks_and_utf16() {
        let mut session = Session::open("😀 cat **cat** cat\n\nno match\n\ncat and *cat*");
        session.select(0, 0).unwrap();
        let text: Vec<u16> = session.text().encode_utf16().collect();
        let matches = session.find("cat", &FindOptions::default());
        let slices: Vec<String> =
            matches.iter().map(|m| String::from_utf16_lossy(&text[m.from..m.to])).collect();
        assert_eq!(slices, ["cat", "cat", "cat", "cat", "cat"]);
        assert_eq!(
            matches,
            [
                MatchView { from: 3, to: 6 },
                MatchView { from: 9, to: 12 },
                MatchView { from: 15, to: 18 },
                MatchView { from: 28, to: 31 },
                MatchView { from: 37, to: 40 },
            ]
        );
    }

    #[test]
    fn view_jumps_to_visible_range_and_handles_boundaries() {
        let session = Session::open("first\n\nsecond **bold**\n\nthird\n\nfourth");
        // Lines: "first" (0..5), "second **bold**" (6..21), "third" (22..27), "fourth" (28..34)
        let spans = |from: usize, to: usize| -> Vec<(usize, usize)> {
            session.view(from, to).blocks.into_iter().map(|b| (b.from, b.to)).collect()
        };
        assert_eq!(spans(0, 0), [(0, 5)]);
        assert_eq!(spans(5, 5), [(0, 5)]);
        assert_eq!(spans(6, 6), [(6, 21)]);
        assert_eq!(spans(10, 25), [(6, 21), (22, 27)]);
        assert_eq!(spans(22, 27), [(22, 27)]);
        assert_eq!(spans(28, 34), [(28, 34)]);
        assert_eq!(spans(34, 34), [(28, 34)]);
        assert_eq!(spans(35, 100), []);
        assert_eq!(spans(0, usize::MAX), [(0, 5), (6, 21), (22, 27), (28, 34)]);

        // Empty replica produces an empty view without panicking.
        let empty = Session::replica(Syntax::standard());
        assert!(empty.view(0, 10).blocks.is_empty());
    }
}
