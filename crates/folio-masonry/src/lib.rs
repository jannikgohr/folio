//! The Folio editor as a Masonry widget.
//!
//! Every block is a Parley layout. A layout is kept until its block's shown
//! text, styles or width change. The block with the caret shows the markers
//! of the constructs the selection touches, every other block shows its
//! content formatted. See [`view`].

mod view;

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use folio_editor::{BufferSelection, Editor, Selection};
use folio_markdown::{attr, import, save};
use folio_model::{
    Affinity, AttrValue, BlockId, Doc, MarkValue, Node, Origin, Parent, Position, Schema, TextKind, kind,
    mark,
};
use masonry::accesskit::{Node as AccessNode, NodeId, Role, TextSelection, Toggled};
use masonry::core::keyboard::{Key, KeyState, NamedKey};
use masonry::core::{
    AccessCtx, AccessEvent, BoxConstraints, BrushIndex, ChildrenIds, EventCtx, Ime, LayoutCtx, PaintCtx,
    PointerButton, PointerButtonEvent, PointerEvent, PointerUpdate, PropertiesMut, PropertiesRef,
    RegisterCtx, TextEvent, Widget, WidgetId, render_text,
};
use masonry::kurbo::{Affine, BezPath, Line, Point, Rect, Size, Stroke, Vec2};
use masonry::parley::style::{FontFamily, FontStack, FontStyle, FontWeight, GenericFamily, LineHeight};
use masonry::parley::{Cursor, FontContext, Layout, LayoutAccessibility, LayoutContext, StyleProperty};
use masonry::peniko::{Brush, Color, Fill};
use masonry::util::bounding_box_to_rect;
use masonry::vello::Scene;
use masonry::{TextAlign, TextAlignOptions};

pub use view::{Shown, Style};

const PADDING: f64 = 32.0;
const INDENT: f64 = 26.0;
const GAP: f64 = 10.0;
const FONT_SIZE: f32 = 16.0;
const HEADING_SIZES: [f32; 6] = [30.0, 25.0, 21.0, 18.0, 16.0, 16.0];

const DIM: usize = 1;
const LINK: usize = 2;

fn brushes() -> [Brush; 3] {
    [
        Color::from_rgb8(0x22, 0x24, 0x2a).into(),
        Color::from_rgb8(0xa0, 0xa4, 0xad).into(),
        Color::from_rgb8(0x1f, 0x5f, 0xd0).into(),
    ]
}

/// What the widget tells its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolioAction {
    /// The document changed or was saved. `unsaved` says whether it differs
    /// from the file, and `message` what a save reported.
    Status { unsaved: bool, message: Option<String> },
    /// A link was activated with Ctrl and a click.
    OpenLink(String),
}

/// One block as it is drawn.
struct Row {
    id: BlockId,
    kind: String,
    x: f64,
    y: f64,
    height: f64,
    /// What the block shows and how that maps to its source: the buffer
    /// for the block with the caret, the content for the others.
    shown: Shown,
    /// The laid out text, for blocks that have text, and what it was made
    /// from.
    layout: Option<(u64, Layout<BrushIndex>)>,
    /// The bullet or number of a list item, drawn in front.
    marker: Option<Layout<BrushIndex>>,
    /// The box of a task and whether it is ticked.
    task: Option<bool>,
    /// The level of a heading.
    level: Option<usize>,
}

impl Row {
    fn rect(&self, width: f64) -> Rect {
        Rect::new(self.x, self.y, width - PADDING, self.y + self.height)
    }

    fn layout(&self) -> Option<&Layout<BrushIndex>> {
        self.layout.as_ref().map(|(_, layout)| layout)
    }

    /// Where the box of a task is drawn.
    fn task_box(&self) -> Rect {
        let side = 13.0;
        let top = self.y + (f64::from(FONT_SIZE) * 1.5 - side) / 2.0;
        Rect::new(self.x - side - 9.0, top, self.x - 9.0, top + side)
    }
}

/// A vertical bar in front of a quote.
struct Bar {
    x: f64,
    top: f64,
    bottom: f64,
}

/// The editor widget. It owns the editing session.
pub struct FolioView {
    editor: Editor,
    /// Where Ctrl+S writes the document.
    path: Option<PathBuf>,
    rows: Vec<Row>,
    bars: Vec<Bar>,
    width: f64,
    height: f64,
    /// The column that Up and Down try to keep.
    column: Option<f32>,
    /// Text an input method is composing, and the caret inside it.
    preedit: Option<(String, usize)>,
    /// The document as it was last saved or loaded.
    saved: Vec<u8>,
    unsaved: bool,
    /// What Ctrl+C or Ctrl+X took, until the event handler hands it on.
    copied: Option<String>,
    actions: Vec<FolioAction>,
    /// The accessibility node of each block, and Parley's record of the
    /// text runs below it.
    access: HashMap<BlockId, (NodeId, LayoutAccessibility)>,
    /// How many layouts had to be made since the last event. Tests read
    /// this.
    laid_out: usize,
}

impl FolioView {
    pub fn new(editor: Editor, path: Option<PathBuf>) -> Self {
        let saved = editor.doc().state_vector();
        FolioView {
            editor,
            path,
            rows: Vec::new(),
            bars: Vec::new(),
            width: 0.0,
            height: 0.0,
            column: None,
            preedit: None,
            saved,
            unsaved: false,
            copied: None,
            actions: Vec::new(),
            access: HashMap::new(),
            laid_out: 0,
        }
    }

    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    /// The text every block shows, top to bottom.
    pub fn shown_texts(&self) -> Vec<&str> {
        self.rows.iter().filter(|row| row.layout.is_some()).map(|row| row.shown.text.as_str()).collect()
    }

    /// How many blocks had to be laid out again since the last event.
    pub fn laid_out(&self) -> usize {
        self.laid_out
    }

    fn text_layout(
        fcx: &mut FontContext,
        lcx: &mut LayoutContext<BrushIndex>,
        text: &str,
        size: f32,
        styles: &[(Range<usize>, Style)],
        width: f64,
    ) -> Layout<BrushIndex> {
        // Parley gives an empty text no line to put the caret on.
        let text = if text.is_empty() { " " } else { text };
        let mut builder = lcx.ranged_builder(fcx, text, 1.0, true);
        builder.push_default(StyleProperty::FontSize(size));
        builder.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(1.5)));
        builder.push_default(StyleProperty::FontStack(FontStack::Single(FontFamily::Generic(
            GenericFamily::SystemUi,
        ))));
        for (range, style) in styles {
            if range.start >= range.end || range.end > text.len() {
                continue;
            }
            let property = match style {
                Style::Bold => StyleProperty::FontWeight(FontWeight::BOLD),
                Style::Italic => StyleProperty::FontStyle(FontStyle::Italic),
                Style::Strike => StyleProperty::Strikethrough(true),
                Style::Mono => {
                    StyleProperty::FontStack(FontStack::Single(FontFamily::Generic(GenericFamily::Monospace)))
                }
                Style::Dim => StyleProperty::Brush(BrushIndex(DIM)),
                Style::Link => StyleProperty::Brush(BrushIndex(LINK)),
                Style::Composing => StyleProperty::Underline(true),
            };
            builder.push(property, range.clone());
        }
        let mut layout = builder.build(text);
        layout.break_all_lines(Some(width.max(40.0) as f32));
        layout.align(None, TextAlign::Start, TextAlignOptions::default());
        layout
    }

    /// Bring the rows up to date with the document. Blocks whose text,
    /// styles and width are as before keep their layout.
    fn rebuild(&mut self, fcx: &mut FontContext, lcx: &mut LayoutContext<BrushIndex>) {
        let tree = self.editor.doc().tree();
        let mut old: HashMap<BlockId, (u64, Layout<BrushIndex>)> =
            self.rows.drain(..).filter_map(|row| Some((row.id, row.layout?))).collect();
        let mut rows = Vec::new();
        let mut bars = Vec::new();
        let mut y = PADDING;
        self.walk(&tree.blocks, PADDING, &mut y, &mut rows, &mut bars, &mut old, fcx, lcx);
        self.rows = rows;
        self.bars = bars;
        self.height = y + PADDING;
    }

    /// What a block shows right now.
    fn shown(&self, node: &Node, text_kind: TextKind) -> Shown {
        let buffer = self.editor.buffer().filter(|buffer| buffer.block() == &node.id);
        let mut shown = match (buffer, text_kind) {
            (Some(buffer), TextKind::Rich) => {
                Shown::of_buffer(buffer.text(), buffer.parsed(), buffer.selection().range())
            }
            (Some(buffer), _) => Shown::of_plain(buffer.text()),
            (None, TextKind::Rich) => Shown::of_content(&node.text),
            (None, _) => Shown::of_plain(&node.text.plain_text()),
        };
        if let (Some(buffer), Some((preedit, _))) = (buffer, &self.preedit) {
            shown.compose(buffer.selection().head, preedit);
        }
        if node.kind == kind::HEADING {
            shown.styles.push((0..shown.text.len(), Style::Bold));
        }
        shown
    }

    #[allow(clippy::too_many_arguments)]
    fn walk(
        &mut self,
        nodes: &[Node],
        left: f64,
        y: &mut f64,
        rows: &mut Vec<Row>,
        bars: &mut Vec<Bar>,
        old: &mut HashMap<BlockId, (u64, Layout<BrushIndex>)>,
        fcx: &mut FontContext,
        lcx: &mut LayoutContext<BrushIndex>,
    ) {
        let schema = self.editor.doc().schema().clone();
        let mut number = 0;
        for node in nodes {
            let is_item = node.kind == kind::LIST_ITEM;
            let ordered = is_item && node.attrs.get(attr::ORDERED) == Some(&AttrValue::Bool(true));
            number = match (ordered, node.attrs.get(attr::START)) {
                (true, Some(AttrValue::Int(start))) => *start,
                (true, _) => number + 1,
                _ => 0,
            };
            let x = if is_item { left + INDENT } else { left };
            let top = *y;
            let mut row = Row {
                id: node.id.clone(),
                kind: node.kind.clone(),
                x,
                y: top,
                height: 0.0,
                shown: Shown::default(),
                layout: None,
                marker: None,
                task: None,
                level: None,
            };
            if let Some(checked) = node.attrs.get(attr::CHECKED).filter(|_| is_item) {
                row.task = Some(checked == &AttrValue::Bool(true));
            } else if is_item {
                let marker = if ordered { format!("{number}.") } else { "•".to_owned() };
                let dim = (0..marker.len(), Style::Dim);
                row.marker = Some(Self::text_layout(fcx, lcx, &marker, FONT_SIZE, &[dim], INDENT * 3.0));
            }
            let text_kind = schema.spec(&node.kind).text;
            if text_kind == TextKind::None {
                row.height = if node.kind == kind::DIVIDER { 17.0 } else { 0.0 };
            } else {
                if node.kind == kind::HEADING {
                    row.level = Some(match node.attrs.get(attr::LEVEL) {
                        Some(AttrValue::Int(level)) => (*level).clamp(1, 6) as usize,
                        _ => 1,
                    });
                }
                let size = row.level.map_or(FONT_SIZE, |level| HEADING_SIZES[level - 1]);
                row.shown = self.shown(node, text_kind);
                let width = self.width - x - PADDING;
                let mut hasher = DefaultHasher::new();
                (&row.shown.text, &row.shown.styles, size.to_bits(), width.to_bits()).hash(&mut hasher);
                let key = hasher.finish();
                let layout = match old.remove(&node.id) {
                    Some((old_key, layout)) if old_key == key => layout,
                    _ => {
                        self.laid_out += 1;
                        Self::text_layout(fcx, lcx, &row.shown.text, size, &row.shown.styles, width)
                    }
                };
                row.height = f64::from(layout.height());
                row.layout = Some((key, layout));
            }
            *y += row.height;
            let has_own_line = row.height > 0.0;
            rows.push(row);
            if !node.children.is_empty() {
                if has_own_line {
                    *y += GAP / 2.0;
                }
                let inner = if node.kind == kind::QUOTE { left + INDENT * 0.75 } else { x };
                self.walk(&node.children, inner, y, rows, bars, old, fcx, lcx);
                *y -= GAP;
            }
            if node.kind == kind::QUOTE {
                bars.push(Bar { x: left + 4.0, top, bottom: *y });
            }
            *y += GAP;
        }
    }

    fn row_of(&self, id: &BlockId) -> Option<usize> {
        self.rows.iter().position(|row| &row.id == id)
    }

    fn is_focused(&self, row: &Row) -> bool {
        self.editor.buffer().is_some_and(|buffer| buffer.block() == &row.id)
    }

    /// Where a position is in the text its block shows.
    fn shown_offset(&self, row: &Row, position: &Position) -> usize {
        match self.editor.buffer().filter(|buffer| buffer.block() == &row.id) {
            Some(buffer) => {
                row.shown.to_shown(buffer.parsed().map.to_buffer(position.offset, position.affinity))
            }
            None => row.shown.to_shown(position.offset as usize),
        }
    }

    /// The document position of a place in the text a block shows.
    fn position(&self, row: &Row, shown: usize) -> Position {
        let source = row.shown.to_source(shown);
        match self.editor.buffer().filter(|buffer| buffer.block() == &row.id) {
            Some(buffer) => buffer.position(source.min(buffer.text().len())),
            None => Position::new(row.id.clone(), source as u32, Affinity::After),
        }
    }

    /// The caret in widget coordinates.
    fn caret_rect(&self) -> Option<Rect> {
        let buffer = self.editor.buffer()?;
        let row = &self.rows[self.row_of(buffer.block())?];
        let layout = row.layout()?;
        let composing = self.preedit.as_ref().map_or(0, |(_, caret)| *caret);
        let index = row.shown.to_shown(buffer.selection().head) + composing;
        let cursor = Cursor::from_byte_index(layout, index, Default::default());
        Some(bounding_box_to_rect(cursor.geometry(layout, 1.5)) + Vec2::new(row.x, row.y))
    }

    /// The block and the place in its text under a point.
    fn hit(&self, point: Point) -> Option<(usize, usize)> {
        let texts = || self.rows.iter().enumerate().filter(|(_, row)| row.layout.is_some());
        let (index, row) =
            texts().find(|(_, row)| point.y < row.y + row.height).or_else(|| texts().next_back())?;
        let layout = row.layout()?;
        let cursor = Cursor::from_point(layout, (point.x - row.x) as f32, (point.y - row.y) as f32);
        Some((index, cursor.index()))
    }

    /// Put the head of the selection at a place in a block. With `extend`
    /// the anchor stays.
    fn select_at(&mut self, row: usize, shown: usize, extend: bool) {
        let row = &self.rows[row];
        let selection = self.editor.selection();
        // Inside the block with the caret the buffer is more exact than a
        // position: it tells the two sides of a marker apart.
        let within = selection.as_ref().is_some_and(|selection| selection.anchor.block == row.id);
        if self.is_focused(row) && (!extend || within) {
            let head = row.shown.to_source(shown);
            let anchor = match self.editor.buffer() {
                Some(buffer) if extend => buffer.selection().anchor,
                _ => head,
            };
            let _ = self.editor.set_selection(BufferSelection { anchor, head });
            return;
        }
        let head = self.position(row, shown);
        let anchor = match selection {
            Some(selection) if extend => selection.anchor,
            _ => head.clone(),
        };
        let _ = self.editor.select(&Selection { anchor, head });
    }

    /// Move the caret one line up or down, into the next block at the edge.
    fn move_vertically(&mut self, down: bool, extend: bool) {
        let Some(caret) = self.caret_rect() else { return };
        let Some(buffer) = self.editor.buffer() else { return };
        let Some(current) = self.row_of(buffer.block()) else { return };
        let x = *self.column.get_or_insert(caret.x0 as f32);
        let row = &self.rows[current];
        let y = if down { caret.y1 + 2.0 } else { caret.y0 - 2.0 };
        let (target, y) = if y >= row.y && y < row.y + row.height {
            (current, y)
        } else {
            let mut texts = self.rows.iter().enumerate().filter(|(_, row)| row.layout.is_some());
            let next = if down {
                texts.find(|(index, _)| *index > current)
            } else {
                texts.rfind(|(index, _)| *index < current)
            };
            match next {
                Some((index, row)) => (index, if down { row.y + 1.0 } else { row.y + row.height - 1.0 }),
                None => return,
            }
        };
        let row = &self.rows[target];
        let Some(layout) = row.layout() else { return };
        let shown = Cursor::from_point(layout, x - row.x as f32, (y - row.y) as f32).index();
        self.select_at(target, shown, extend);
    }

    /// Move to the start or the end of the line the caret is on, as the
    /// line is broken on the screen.
    fn move_to_line_edge(&mut self, end: bool, extend: bool) {
        let Some(caret) = self.caret_rect() else { return };
        let Some(buffer) = self.editor.buffer() else { return };
        let Some(current) = self.row_of(buffer.block()) else { return };
        let row = &self.rows[current];
        let Some(layout) = row.layout() else { return };
        let x = if end { f32::MAX } else { 0.0 };
        let y = (caret.y0 + caret.y1) / 2.0 - row.y;
        let shown = Cursor::from_point(layout, x, y as f32).index();
        self.select_at(current, shown, extend);
    }

    fn save(&mut self) {
        let message = match &self.path {
            None => "No file to save to".to_owned(),
            Some(path) => match save(path, &self.editor.doc().tree().to_blocks()) {
                Ok(()) => {
                    self.saved = self.editor.doc().state_vector();
                    self.unsaved = false;
                    format!("Saved {}", path.display())
                }
                Err(error) => error.to_string(),
            },
        };
        self.actions.push(FolioAction::Status { unsaved: self.unsaved, message: Some(message) });
    }

    /// The destination of the link at a place in a block.
    fn link_at(&self, row: &Row, shown: usize) -> Option<String> {
        let position = self.position(row, shown);
        let content = self.editor.doc().inline(&row.id)?;
        let mut offset = 0;
        for unit in content.units() {
            let end = offset + unit.kind.len();
            if position.offset >= offset && position.offset < end {
                return match unit.marks.get(mark::LINK)? {
                    MarkValue::Attrs(attrs) => attrs.get("href").cloned(),
                    MarkValue::On => None,
                };
            }
            offset = end;
        }
        None
    }

    /// Handle a key. Returns whether it meant something.
    fn key(&mut self, key: &Key, shift: bool, command: bool) -> bool {
        let keep_column = matches!(key, Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown));
        if !keep_column {
            self.column = None;
        }
        let in_code = |view: &Self| {
            let kind = view.editor.buffer().and_then(|buffer| view.editor.doc().kind(buffer.block()));
            kind.as_deref() == Some(kind::CODE_BLOCK)
        };
        let done = match key {
            Key::Character(c) if command => match c.to_lowercase().as_str() {
                "b" => self.editor.toggle_mark(mark::STRONG).map(drop),
                "i" => self.editor.toggle_mark(mark::EM).map(drop),
                "e" => self.editor.toggle_mark(mark::CODE).map(drop),
                "a" => self.editor.select_all(),
                "c" | "x" => {
                    let text = self.editor.selected_markdown();
                    let cut = c.eq_ignore_ascii_case("x") && !text.is_empty();
                    if !text.is_empty() {
                        self.copied = Some(text);
                    }
                    if cut { self.editor.delete_selection() } else { Ok(()) }
                }
                "z" if shift => self.editor.redo().then_some(()).map_or(Ok(()), Ok),
                "z" => self.editor.undo().then_some(()).map_or(Ok(()), Ok),
                "y" => self.editor.redo().then_some(()).map_or(Ok(()), Ok),
                "s" => {
                    self.save();
                    Ok(())
                }
                _ => return false,
            },
            Key::Character(text) => self.editor.insert(text),
            Key::Named(NamedKey::Enter) if command && shift => self.editor.open_above(),
            Key::Named(NamedKey::Enter) if command => self.editor.exit_block(),
            Key::Named(NamedKey::Enter) if shift => self.editor.insert("\n"),
            Key::Named(NamedKey::Enter) => self.editor.enter(),
            Key::Named(NamedKey::Backspace) if command => self.editor.delete_word(false),
            Key::Named(NamedKey::Backspace) => self.editor.backspace(),
            Key::Named(NamedKey::Delete) if command => self.editor.delete_word(true),
            Key::Named(NamedKey::Delete) => self.editor.delete(),
            Key::Named(NamedKey::Tab) if shift => self.editor.outdent(),
            Key::Named(NamedKey::Tab) => self.editor.indent(),
            Key::Named(NamedKey::ArrowLeft) if command => self.editor.move_word(false, shift),
            Key::Named(NamedKey::ArrowRight) if command => self.editor.move_word(true, shift),
            Key::Named(NamedKey::ArrowLeft) => self.editor.move_caret(false, shift),
            Key::Named(NamedKey::ArrowRight) => self.editor.move_caret(true, shift),
            Key::Named(NamedKey::ArrowUp) if command => self.editor.move_up(),
            Key::Named(NamedKey::ArrowDown) if command => self.editor.move_down(),
            Key::Named(NamedKey::ArrowUp) => {
                let before = self.editor.selection();
                self.move_vertically(false, shift);
                // Up on the first line of code that opens the document has
                // nowhere to go, so it makes room above.
                let stuck = !shift && self.editor.selection() == before && self.editor.in_first_block();
                if stuck && in_code(self) { self.editor.open_above() } else { Ok(()) }
            }
            Key::Named(NamedKey::ArrowDown) => {
                let before = self.editor.selection();
                self.move_vertically(true, shift);
                // The same at the end of the document.
                let stuck = !shift && self.editor.selection() == before && self.editor.in_last_block();
                if stuck && in_code(self) { self.editor.exit_block() } else { Ok(()) }
            }
            Key::Named(key @ (NamedKey::Home | NamedKey::End)) => {
                self.move_to_line_edge(*key == NamedKey::End, shift);
                Ok(())
            }
            _ => return false,
        };
        if let Err(error) = done {
            self.actions
                .push(FolioAction::Status { unsaved: self.unsaved, message: Some(error.to_string()) });
        }
        true
    }

    /// After a change: lay out again, keep the caret on the screen and
    /// tell the host what happened.
    fn changed(&mut self, ctx: &mut EventCtx<'_>) {
        self.laid_out = 0;
        let (fcx, lcx) = ctx.text_contexts();
        self.rebuild(fcx, lcx);
        if let Some(caret) = self.caret_rect() {
            ctx.request_scroll_to(caret.inflate(0.0, 24.0));
            // The input method puts its window next to the caret.
            ctx.set_ime_area(caret);
        }
        if let Some(text) = self.copied.take() {
            ctx.set_clipboard(text);
        }
        let unsaved = self.editor.doc().state_vector() != self.saved;
        if unsaved != self.unsaved {
            self.unsaved = unsaved;
            self.actions.push(FolioAction::Status { unsaved, message: None });
        }
        for action in self.actions.drain(..) {
            ctx.submit_action::<FolioAction>(action);
        }
        ctx.request_layout();
        ctx.request_render();
        ctx.request_accessibility_update();
    }
}

/// Open an editor on a Markdown text with the caret in its first block.
pub fn open(markdown: &str) -> Editor {
    let mut doc = Doc::new(Arc::new(Schema::core()));
    let mut blocks = import(markdown);
    if blocks.is_empty() {
        blocks = import("<br>");
    }
    doc.edit(Origin::System, |edit| {
        for block in &blocks {
            edit.insert_tree(Parent::Root, u32::MAX, block).expect("an imported file is a valid document");
        }
    });
    let tree = doc.tree();
    let first = tree.iter().find(|node| doc.schema().spec(&node.kind).text != TextKind::None);
    let caret = first.map(|node| Position::new(node.id.clone(), 0, Affinity::After));
    let mut editor = Editor::new(doc);
    if let Some(caret) = caret {
        editor.focus(&caret).expect("the block was just read from the tree");
    }
    editor
}

impl Widget for FolioView {
    type Action = FolioAction;

    fn on_pointer_event(
        &mut self,
        ctx: &mut EventCtx<'_>,
        _props: &mut PropertiesMut<'_>,
        event: &PointerEvent,
    ) {
        match event {
            PointerEvent::Down(PointerButtonEvent {
                button: None | Some(PointerButton::Primary),
                state,
                ..
            }) => {
                let point = ctx.local_position(state.position);
                ctx.request_focus();
                self.column = None;
                self.preedit = None;
                // A click on the box of a task ticks it.
                let task = self.rows.iter().find(|row| row.task.is_some() && row.task_box().contains(point));
                if let Some(id) = task.map(|row| row.id.clone()) {
                    let _ = self.editor.toggle_task(&id);
                    self.changed(ctx);
                    return;
                }
                let Some((row, shown)) = self.hit(point) else { return };
                let command =
                    if cfg!(target_os = "macos") { state.modifiers.meta() } else { state.modifiers.ctrl() };
                if let Some(href) = self.link_at(&self.rows[row], shown).filter(|_| command) {
                    self.actions.push(FolioAction::OpenLink(href));
                    self.changed(ctx);
                    return;
                }
                self.select_at(row, shown, state.modifiers.shift());
                let _ = match state.count {
                    2 => self.editor.select_word(),
                    3 => self.editor.select_block(),
                    _ => Ok(()),
                };
                self.changed(ctx);
                ctx.capture_pointer();
            }
            PointerEvent::Move(PointerUpdate { current, .. }) if ctx.is_active() => {
                let point = ctx.local_position(current.position);
                if let Some((row, shown)) = self.hit(point) {
                    let before = self.editor.selection();
                    self.select_at(row, shown, true);
                    if self.editor.selection() != before {
                        self.changed(ctx);
                    }
                }
            }
            _ => {}
        }
    }

    fn on_text_event(&mut self, ctx: &mut EventCtx<'_>, _props: &mut PropertiesMut<'_>, event: &TextEvent) {
        let handled = match event {
            // While text is being composed, keys belong to the input method.
            TextEvent::Keyboard(event) if event.state == KeyState::Down && self.preedit.is_none() => {
                // Windows reports AltGr as Ctrl and Alt together. That is how
                // a German keyboard types `@`, `{` and `\\`, so it is no
                // command.
                let command = if cfg!(target_os = "macos") {
                    event.modifiers.meta()
                } else {
                    event.modifiers.ctrl() && !event.modifiers.alt()
                };
                self.key(&event.key, event.modifiers.shift(), command)
            }
            TextEvent::Ime(Ime::Preedit(text, caret)) => {
                let caret = caret.map_or(text.len(), |(_, end)| end.min(text.len()));
                self.preedit = (!text.is_empty()).then(|| (text.clone(), caret));
                true
            }
            TextEvent::Ime(Ime::Commit(text)) => {
                self.preedit = None;
                if let Err(error) = self.editor.insert(text) {
                    self.actions.push(FolioAction::Status {
                        unsaved: self.unsaved,
                        message: Some(error.to_string()),
                    });
                }
                true
            }
            TextEvent::Ime(Ime::Disabled) => self.preedit.take().is_some(),
            TextEvent::ClipboardPaste(text) => {
                if let Err(error) = self.editor.paste(text) {
                    self.actions.push(FolioAction::Status {
                        unsaved: self.unsaved,
                        message: Some(error.to_string()),
                    });
                }
                true
            }
            _ => false,
        };
        if handled {
            self.changed(ctx);
            ctx.set_handled();
        }
    }

    fn on_access_event(
        &mut self,
        _ctx: &mut EventCtx<'_>,
        _props: &mut PropertiesMut<'_>,
        _event: &AccessEvent,
    ) {
    }

    fn accepts_focus(&self) -> bool {
        true
    }

    fn accepts_text_input(&self) -> bool {
        true
    }

    fn register_children(&mut self, _ctx: &mut RegisterCtx<'_>) {}

    fn layout(
        &mut self,
        ctx: &mut LayoutCtx<'_>,
        _props: &mut PropertiesMut<'_>,
        bc: &BoxConstraints,
    ) -> Size {
        self.width = if bc.is_width_bounded() { bc.max().width } else { 720.0 };
        let (fcx, lcx) = ctx.text_contexts();
        self.rebuild(fcx, lcx);
        let height = if bc.is_height_bounded() { self.height.max(bc.max().height) } else { self.height };
        Size::new(self.width, height)
    }

    fn paint(&mut self, ctx: &mut PaintCtx<'_>, _props: &PropertiesRef<'_>, scene: &mut Scene) {
        let fill = |scene: &mut Scene, color: Color, rect: Rect| {
            scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &rect);
        };
        fill(scene, Color::from_rgb8(0xfc, 0xfc, 0xfa), ctx.size().to_rect());
        let brushes = brushes();
        let line = Color::from_rgb8(0xd4, 0xd6, 0xdb);
        let accent = Color::from_rgb8(0x1f, 0x5f, 0xd0);

        for bar in &self.bars {
            fill(scene, line, Rect::new(bar.x, bar.top, bar.x + 3.0, bar.bottom));
        }
        for row in &self.rows {
            if row.kind == kind::CODE_BLOCK || row.kind == kind::OPAQUE || row.kind == kind::FRONTMATTER {
                fill(scene, Color::from_rgb8(0xf0, 0xf1, 0xf3), row.rect(self.width).inflate(8.0, 4.0));
            }
            if row.kind == kind::DIVIDER {
                let y = row.y + row.height / 2.0;
                let rule = Line::new((row.x, y), (self.width - PADDING, y));
                scene.stroke(&Stroke::new(1.5), Affine::IDENTITY, line, None, &rule);
            }
        }

        // The selection, block by block.
        let focused = ctx.is_focus_target();
        if let Some(selection) = self.editor.selection().filter(|selection| !selection.is_caret())
            && let (Some(anchor), Some(head)) =
                (self.row_of(&selection.anchor.block), self.row_of(&selection.head.block))
        {
            // Within one block the buffer knows both ends exactly.
            let own = self.editor.buffer().filter(|_| anchor == head).map(|buffer| buffer.selection());
            let (anchor_at, head_at) = match own {
                Some(own) => {
                    let shown = &self.rows[head].shown;
                    ((anchor, shown.to_shown(own.anchor)), (head, shown.to_shown(own.head)))
                }
                None => (
                    (anchor, self.shown_offset(&self.rows[anchor], &selection.anchor)),
                    (head, self.shown_offset(&self.rows[head], &selection.head)),
                ),
            };
            let (start, end) = if anchor_at <= head_at { (anchor_at, head_at) } else { (head_at, anchor_at) };
            for (index, row) in self.rows.iter().enumerate().take(end.0 + 1).skip(start.0) {
                let Some(layout) = row.layout() else { continue };
                let from = if index == start.0 { start.1 } else { 0 };
                let to = if index == end.0 { end.1 } else { usize::MAX };
                let range = masonry::parley::Selection::new(
                    Cursor::from_byte_index(layout, from, Default::default()),
                    Cursor::from_byte_index(layout, to, Default::default()),
                );
                for (rect, _) in range.geometry(layout) {
                    let rect = bounding_box_to_rect(rect) + Vec2::new(row.x, row.y);
                    fill(scene, Color::from_rgb8(0xc7, 0xdc, 0xfb), rect);
                }
            }
        }

        for row in &self.rows {
            if let Some(checked) = row.task {
                // Drawn, since not every font has the box characters.
                let frame = row.task_box().to_rounded_rect(3.0);
                if checked {
                    scene.fill(Fill::NonZero, Affine::IDENTITY, accent, None, &frame);
                    let origin = Vec2::new(frame.rect().x0, frame.rect().y0);
                    let mut tick = BezPath::new();
                    tick.move_to(Point::new(3.0, 6.8) + origin);
                    tick.line_to(Point::new(5.6, 9.4) + origin);
                    tick.line_to(Point::new(10.2, 3.9) + origin);
                    scene.stroke(&Stroke::new(1.7), Affine::IDENTITY, Color::WHITE, None, &tick);
                } else {
                    scene.stroke(&Stroke::new(1.3), Affine::IDENTITY, &brushes[DIM], None, &frame);
                }
            }
            if let Some(marker) = &row.marker {
                let x = row.x - f64::from(marker.width()) - 8.0;
                render_text(scene, Affine::translate((x, row.y)), marker, &brushes, true);
            }
            if let Some(layout) = row.layout() {
                render_text(scene, Affine::translate((row.x, row.y)), layout, &brushes, true);
            }
        }
        if focused && let Some(caret) = self.caret_rect() {
            fill(scene, accent, caret);
        }
    }

    fn accessibility_role(&self) -> Role {
        Role::Document
    }

    /// Every block is a node with its text runs below it, so a screen
    /// reader can read by block and by line and follow the caret. The
    /// blocks are a flat list for now, nesting is not told.
    fn accessibility(&mut self, ctx: &mut AccessCtx<'_>, _props: &PropertiesRef<'_>, node: &mut AccessNode) {
        let mut access = std::mem::take(&mut self.access);
        access.retain(|id, _| self.rows.iter().any(|row| &row.id == id));
        for row in &self.rows {
            let Some(layout) = row.layout() else { continue };
            let (id, runs) = access
                .entry(row.id.clone())
                .or_insert_with(|| (NodeId::from(WidgetId::next()), LayoutAccessibility::default()));
            let mut block = AccessNode::new(match row.kind.as_str() {
                kind::HEADING => Role::Heading,
                kind::LIST_ITEM => Role::ListItem,
                kind::CODE_BLOCK => Role::Code,
                _ => Role::Paragraph,
            });
            if let Some(level) = row.level {
                block.set_level(level);
            }
            if let Some(checked) = row.task {
                block.set_toggled(if checked { Toggled::True } else { Toggled::False });
            }
            let bounds = row.rect(self.width);
            block.set_bounds(masonry::accesskit::Rect {
                x0: bounds.x0,
                y0: bounds.y0,
                x1: bounds.x1,
                y1: bounds.y1,
            });
            // The text the layout was made from, which is never empty.
            let text = if row.shown.text.is_empty() { " " } else { row.shown.text.as_str() };
            let next = || NodeId::from(WidgetId::next());
            runs.build_nodes(text, layout, ctx.tree_update(), &mut block, next, row.x, row.y);
            ctx.tree_update().nodes.push((*id, block));
            node.push_child(*id);
        }
        self.access = access;

        // The selection, as places in the text runs.
        let place = |position: &Position, own: Option<usize>| {
            let row = &self.rows[self.row_of(&position.block)?];
            let (layout, (_, runs)) = (row.layout()?, self.access.get(&row.id)?);
            let shown = own.map_or_else(|| self.shown_offset(row, position), |own| row.shown.to_shown(own));
            Cursor::from_byte_index(layout, shown, Default::default()).to_access_position(layout, runs)
        };
        if let (Some(selection), Some(buffer)) = (self.editor.selection(), self.editor.buffer()) {
            let own = buffer.selection();
            let same_block = selection.anchor.block == selection.head.block;
            let anchor = place(&selection.anchor, same_block.then_some(own.anchor));
            let focus = place(&selection.head, Some(own.head));
            if let (Some(anchor), Some(focus)) = (anchor, focus) {
                node.set_text_selection(TextSelection { anchor, focus });
            }
        }
    }

    fn children_ids(&self) -> ChildrenIds {
        ChildrenIds::new()
    }
}
