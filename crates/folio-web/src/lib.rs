//! The Folio core for the web view: an editor and its projection behind
//! wasm-bindgen.
//!
//! Offsets cross into JavaScript in UTF-16 code units, which is how
//! JavaScript strings and CodeMirror count. The projection counts in them
//! for the view, line by line.

use folio_editor::{Change, Editor, EditorError, Look, Projection, Syntax, Unit, Update, decorate};
use std::collections::BTreeMap;

use serde::Serialize;
use wasm_bindgen::prelude::*;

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
}

/// How a stretch of text looks: `hidden`, `replaced`, `marker`, `mark` or
/// `atom`. `value` is the replacement text, the mark's name or the atom's
/// kind, and `attrs` are an atom's attributes, such as an image's `src`.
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
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct View {
    pub blocks: Vec<BlockView>,
    pub decorations: Vec<DecorationView>,
}

/// The editor and its projection, in the units of JavaScript.
pub struct Session {
    editor: Editor,
    projection: Projection,
}

impl Session {
    pub fn open(markdown: &str) -> Self {
        Session::with_editor(Editor::open(markdown, Syntax::standard()))
    }

    /// An empty replica that is about to get its content from another one.
    pub fn replica() -> Self {
        let doc = folio_model::Doc::new(std::sync::Arc::new(folio_model::Schema::core()));
        Session::with_editor(Editor::with_syntax(doc, Syntax::standard()))
    }

    fn with_editor(editor: Editor) -> Self {
        let projection = Projection::new(&editor, Unit::Utf16);
        Session { editor, projection }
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
        let update = self.projection.input(&mut self.editor, from, to, insert, anchor, head);
        self.answer(update)
    }

    pub fn select(&mut self, anchor: usize, head: usize) -> Result<ViewUpdate, String> {
        let update = self.projection.select(&mut self.editor, anchor, head);
        self.answer(update)
    }

    /// Run a command of the editor and answer with what the view changes.
    pub fn command(&mut self, name: &str) -> Result<ViewUpdate, String> {
        let editor = &mut self.editor;
        let done = match name {
            "enter" => editor.enter(),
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
            "strong" | "em" | "strike" | "code" => editor.toggle_mark(name).map(|_| ()),
            _ => return Err(format!("no command {name}")),
        };
        self.finish(done)
    }

    /// Tick or untick the task whose line holds `at`.
    pub fn toggle_task(&mut self, at: usize) -> Result<ViewUpdate, String> {
        let starts = self.projection.starts();
        let index = starts[..starts.len() - 1].partition_point(|start| *start <= at).saturating_sub(1);
        let block = self.projection.lines().get(index).map(|line| line.block.clone());
        let block = block.ok_or_else(|| format!("no block at {at}"))?;
        let done = self.editor.toggle_task(&block);
        self.finish(done)
    }

    pub fn paste(&mut self, markdown: &str) -> Result<ViewUpdate, String> {
        let done = self.editor.paste(markdown);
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

    /// The blocks that meet `from..to` and how their text looks.
    pub fn view(&self, from: usize, to: usize) -> View {
        let starts = self.projection.starts();
        let active = self.editor.buffer().map(|buffer| buffer.block().clone());
        let mut view = View::default();
        for (index, line) in self.projection.lines().iter().enumerate() {
            let start = starts[index];
            let end = start + line.len;
            if end < from {
                continue;
            }
            if start > to {
                break;
            }
            let is_active = active.as_ref() == Some(&line.block);
            let selection =
                is_active.then(|| self.editor.buffer().map(|buffer| buffer.selection().range())).flatten();
            let info = &line.info;
            view.blocks.push(BlockView {
                from: start,
                to: end,
                kind: info.kind.clone(),
                depth: info.depth,
                quotes: info.quotes,
                level: info.level,
                number: info.number,
                checked: info.checked,
                info: info.info.clone(),
                row: info.cell.map(|cell| cell.row),
                column: info.cell.map(|cell| cell.column),
                align: info.cell.map(|cell| cell.align),
                active: is_active,
            });
            let parsed = self.projection.parsed(&self.editor, index);
            for decoration in decorate(&parsed, selection) {
                let (look, value, attrs) = match decoration.look {
                    Look::Hidden => ("hidden", None, None),
                    Look::Replaced(text) => ("replaced", Some(text), None),
                    Look::Marker => ("marker", None, None),
                    Look::Mark(name) => ("mark", Some(name), None),
                    Look::Atom(atom) => ("atom", Some(atom.kind), Some(atom.attrs)),
                };
                view.decorations.push(DecorationView {
                    from: start + self.projection.place(index, decoration.range.start),
                    to: start + self.projection.place(index, decoration.range.end),
                    look,
                    value,
                    attrs,
                });
            }
        }
        view.decorations.sort_by_key(|decoration| (decoration.from, decoration.to));
        view
    }

    /// The blocks of the whole document that the view draws as widgets.
    pub fn widgets(&self) -> Vec<WidgetView> {
        let starts = self.projection.starts();
        let active = self.editor.buffer().map(|buffer| buffer.block());
        let mut widgets: Vec<WidgetView> = Vec::new();
        for (index, line) in self.projection.lines().iter().enumerate() {
            let info = &line.info;
            let kind = match info.kind.as_str() {
                folio_model::kind::MATH => "math",
                folio_model::kind::CODE_BLOCK
                    if info.info.as_deref().and_then(|info| info.split_whitespace().next())
                        == Some("mermaid") =>
                {
                    "diagram"
                }
                folio_model::kind::TABLE_CELL => "table",
                _ => continue,
            };
            let (from, to) = (starts[index], starts[index] + line.len);
            let is_active = active == Some(&line.block);
            match widgets.last_mut() {
                Some(table)
                    if kind == "table"
                        && table.kind == "table"
                        && table.to + 1 == from
                        && info.cell.is_some_and(|cell| cell.row + cell.column > 0) =>
                {
                    table.to = to;
                    table.active |= is_active;
                }
                _ => widgets.push(WidgetView { from, to, kind, active: is_active }),
            }
        }
        widgets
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

/// The editor for JavaScript.
#[wasm_bindgen]
pub struct FolioEditor(Session);

fn js<T: Serialize>(value: Result<T, String>) -> Result<JsValue, JsError> {
    let value = value.map_err(|error| JsError::new(&error))?;
    let serializer = serde_wasm_bindgen::Serializer::new().serialize_maps_as_objects(true);
    value.serialize(&serializer).map_err(|error| JsError::new(&error.to_string()))
}

#[wasm_bindgen]
impl FolioEditor {
    #[wasm_bindgen(constructor)]
    pub fn new(markdown: &str) -> FolioEditor {
        FolioEditor(Session::open(markdown))
    }

    /// An empty replica that takes its content from another one.
    pub fn replica() -> FolioEditor {
        FolioEditor(Session::replica())
    }

    pub fn text(&self) -> String {
        self.0.text().to_owned()
    }

    pub fn markdown(&self) -> String {
        self.0.markdown()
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

    #[wasm_bindgen(js_name = toggleTask)]
    pub fn toggle_task(&mut self, at: usize) -> Result<JsValue, JsError> {
        js(self.0.toggle_task(at))
    }

    pub fn copy(&self) -> String {
        self.0.copy()
    }

    pub fn view(&self, from: usize, to: usize) -> Result<JsValue, JsError> {
        js(Ok(self.0.view(from, to)))
    }

    pub fn widgets(&self) -> Result<JsValue, JsError> {
        js(Ok(self.0.widgets()))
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
                (0, 1, "math", true),
                (2, 10, "diagram", false),
                (11, 18, "table", false),
                (19, 20, "table", false)
            ]
        );
    }

    #[test]
    fn a_task_ticks_by_a_place_in_its_text() {
        let mut session = Session::open("a\n\n- [ ] b");
        session.toggle_task(3).unwrap();
        assert_eq!(session.markdown(), "a\n\n- [x] b\n");
    }

    #[test]
    fn two_sessions_meet_through_updates() {
        let mut a = Session::open("one");
        let mut b = Session::replica();
        b.apply_update(&a.encode_update(None).unwrap()).unwrap();
        assert_eq!(b.text(), "one");
        a.input(3, 3, "!", 4, 4).unwrap();
        let update = b.apply_update(&a.encode_update(Some(&b.state_vector())).unwrap()).unwrap();
        assert_eq!(update.changes, [TextChange { from: 3, to: 3, insert: "!".to_owned() }]);
        assert_eq!(b.text(), "one!");
    }
}
