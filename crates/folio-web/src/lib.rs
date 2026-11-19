//! The Folio core for the web view: an editor and its projection behind
//! wasm-bindgen.
//!
//! Offsets cross into JavaScript in UTF-16 code units, which is how
//! JavaScript strings and CodeMirror count. Inside they are UTF-8 bytes, as
//! everywhere in Folio. [`Session`] holds the text the view shows, so every
//! offset is converted against the text it belongs to.

use folio_editor::{Change, Editor, Look, Projection, Syntax, Update, decorate};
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
    /// The block has the caret, so it shows its markers.
    pub active: bool,
}

/// How a stretch of text looks: `hidden`, `replaced`, `marker`, `mark` or
/// `atom`. `value` is the replacement text, the mark's name or the atom's
/// kind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DecorationView {
    pub from: usize,
    pub to: usize,
    pub look: &'static str,
    pub value: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct View {
    pub blocks: Vec<BlockView>,
    pub decorations: Vec<DecorationView>,
}

/// The editor, its projection and the text the view shows.
pub struct Session {
    editor: Editor,
    projection: Projection,
    text: String,
}

impl Session {
    pub fn open(markdown: &str) -> Self {
        let editor = Editor::open(markdown, Syntax::standard());
        let projection = Projection::new(&editor);
        let text = projection.text();
        Session { editor, projection, text }
    }

    /// An empty replica that is about to get its content from another one.
    pub fn replica() -> Self {
        let editor = Editor::with_syntax(
            folio_model::Doc::new(std::sync::Arc::new(folio_model::Schema::core())),
            Syntax::standard(),
        );
        let projection = Projection::new(&editor);
        let text = projection.text();
        Session { editor, projection, text }
    }

    pub fn text(&self) -> &str {
        &self.text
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
        let (from, to) = (to_byte(&self.text, from), to_byte(&self.text, to));
        let mut shown = self.text.clone();
        shown.replace_range(from..to, insert);
        let (anchor, head) = (to_byte(&shown, anchor), to_byte(&shown, head));
        self.text = shown;
        let update = self.projection.input(&mut self.editor, from, to, insert, anchor, head);
        self.answer(update.map_err(|error| error.to_string())?)
    }

    pub fn select(&mut self, anchor: usize, head: usize) -> Result<ViewUpdate, String> {
        let (anchor, head) = (to_byte(&self.text, anchor), to_byte(&self.text, head));
        let update = self.projection.select(&mut self.editor, anchor, head);
        self.answer(update.map_err(|error| error.to_string())?)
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
        done.map_err(|error| error.to_string())?;
        let update = self.projection.refresh(&self.editor);
        self.answer(update)
    }

    /// Tick or untick the task whose text holds `at`.
    pub fn toggle_task(&mut self, at: usize) -> Result<ViewUpdate, String> {
        let at = to_byte(&self.text, at);
        let starts = self.projection.starts();
        let index = starts.partition_point(|start| *start <= at).saturating_sub(1);
        let block = self.projection.lines().get(index).map(|line| line.block.clone());
        let block = block.ok_or_else(|| format!("no block at {at}"))?;
        self.editor.toggle_task(&block).map_err(|error| error.to_string())?;
        let update = self.projection.refresh(&self.editor);
        self.answer(update)
    }

    pub fn paste(&mut self, markdown: &str) -> Result<ViewUpdate, String> {
        self.editor.paste(markdown).map_err(|error| error.to_string())?;
        let update = self.projection.refresh(&self.editor);
        self.answer(update)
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
        self.editor.apply_update(update).map_err(|error| error.to_string())?;
        let update = self.projection.refresh(&self.editor);
        self.answer(update)
    }

    /// The blocks that meet `from..to` and how their text looks.
    pub fn view(&self, from: usize, to: usize) -> View {
        let (from, to) = (to_byte(&self.text, from), to_byte(&self.text, to));
        let starts = self.projection.starts();
        let active = self.editor.buffer().map(|buffer| buffer.block().clone());
        let mut units = Units::new(&self.text);
        let mut view = View::default();
        for (index, line) in self.projection.lines().iter().enumerate() {
            let start = starts[index];
            let end = start + line.text.len();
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
                from: units.at(start),
                to: units.at(end),
                kind: info.kind.clone(),
                depth: info.depth,
                quotes: info.quotes,
                level: info.level,
                number: info.number,
                checked: info.checked,
                active: is_active,
            });
            let parsed = self.projection.parsed(&self.editor, index);
            for decoration in decorate(&parsed, selection) {
                let (look, value) = match decoration.look {
                    Look::Hidden => ("hidden", None),
                    Look::Replaced(text) => ("replaced", Some(text)),
                    Look::Marker => ("marker", None),
                    Look::Mark(name) => ("mark", Some(name)),
                    Look::Atom(kind) => ("atom", Some(kind)),
                };
                view.decorations.push(DecorationView {
                    from: units.at(start + decoration.range.start),
                    to: units.at(start + decoration.range.end),
                    look,
                    value,
                });
            }
        }
        view.decorations.sort_by_key(|decoration| (decoration.from, decoration.to));
        view
    }

    /// Take an answer of the projection: convert it for the view and keep
    /// the text the view has after it.
    fn answer(&mut self, update: Update) -> Result<ViewUpdate, String> {
        let mut changes = Vec::with_capacity(update.changes.len());
        for Change { from, to, insert } in update.changes {
            changes.push(TextChange {
                from: to_unit(&self.text, from),
                to: to_unit(&self.text, to),
                insert: insert.clone(),
            });
            self.text.replace_range(from..to, &insert);
        }
        debug_assert_eq!(self.text, self.projection.text(), "the view holds the projection");
        Ok(ViewUpdate {
            changes,
            anchor: to_unit(&self.text, update.anchor),
            head: to_unit(&self.text, update.head),
        })
    }
}

/// The byte offset of a UTF-16 offset. One inside a surrogate pair goes to
/// the start of its character.
fn to_byte(text: &str, unit: usize) -> usize {
    let mut units = 0;
    for (byte, c) in text.char_indices() {
        if units + c.len_utf16() > unit {
            return byte;
        }
        units += c.len_utf16();
    }
    text.len()
}

fn to_unit(text: &str, byte: usize) -> usize {
    text[..byte].encode_utf16().count()
}

/// Converts increasing byte offsets of one text to UTF-16 offsets without
/// counting from the start each time.
struct Units<'a> {
    text: &'a str,
    byte: usize,
    unit: usize,
}

impl<'a> Units<'a> {
    fn new(text: &'a str) -> Self {
        Units { text, byte: 0, unit: 0 }
    }

    fn at(&mut self, byte: usize) -> usize {
        if byte < self.byte {
            return to_unit(self.text, byte);
        }
        self.unit += self.text[self.byte..byte].encode_utf16().count();
        self.byte = byte;
        self.unit
    }
}

/// The editor for JavaScript.
#[wasm_bindgen]
pub struct FolioEditor(Session);

fn js<T: Serialize>(value: Result<T, String>) -> Result<JsValue, JsError> {
    let value = value.map_err(|error| JsError::new(&error))?;
    serde_wasm_bindgen::to_value(&value).map_err(|error| JsError::new(&error.to_string()))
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
    fn offsets_cross_in_utf16() {
        let text = "a😀é";
        assert_eq!((to_unit(text, 1), to_unit(text, 5), to_unit(text, 7)), (1, 3, 4));
        assert_eq!((to_byte(text, 1), to_byte(text, 2), to_byte(text, 3), to_byte(text, 4)), (1, 1, 5, 7));
        let mut units = Units::new(text);
        assert_eq!((units.at(1), units.at(5), units.at(7)), (1, 3, 4));
    }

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
