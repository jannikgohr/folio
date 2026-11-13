//! The Folio editor as a Masonry widget.
//!
//! This is the first, simple version. Every block is laid out with Parley
//! on each change. The block with the caret shows its Markdown source with
//! the markers dimmed, every other block shows its content formatted.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use folio_editor::{BufferSelection, Editor, Selection};
use folio_markdown::{ConstructKind, attr, import, save};
use folio_model::{
    Affinity, AttrValue, BlockId, Doc, Inline, Node, Origin, Parent, Position, Schema, Span, TextKind, kind,
    mark,
};
use masonry::accesskit::{Node as AccessNode, Role};
use masonry::core::keyboard::{Key, KeyState, NamedKey};
use masonry::core::{
    AccessCtx, AccessEvent, BoxConstraints, BrushIndex, ChildrenIds, EventCtx, Ime, LayoutCtx, NoAction,
    PaintCtx, PointerButton, PointerButtonEvent, PointerEvent, PointerUpdate, PropertiesMut, PropertiesRef,
    RegisterCtx, TextEvent, Widget, render_text,
};
use masonry::kurbo::{Affine, BezPath, Line, Point, Rect, Size, Stroke, Vec2};
use masonry::parley::style::{FontFamily, FontStack, FontStyle, FontWeight, GenericFamily, LineHeight};
use masonry::parley::{Cursor, FontContext, Layout, LayoutContext, StyleProperty};
use masonry::peniko::{Brush, Color, Fill};
use masonry::util::bounding_box_to_rect;
use masonry::vello::Scene;
use masonry::{TextAlign, TextAlignOptions};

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

/// A style over a byte range of the text a block shows.
type Styled = (Range<usize>, StyleProperty<'static, BrushIndex>);

/// One block as it is drawn.
struct Row {
    id: BlockId,
    kind: String,
    x: f64,
    y: f64,
    height: f64,
    /// The laid out text, for blocks that have text.
    layout: Option<Layout<BrushIndex>>,
    /// The bullet or number of a list item, drawn in front.
    marker: Option<Layout<BrushIndex>>,
    /// The box of a task and whether it is ticked.
    task: Option<bool>,
    /// For a block that shows formatted content: where each unit starts in
    /// the shown text and in the content, with the end as the last entry.
    /// The block with the caret shows its buffer and needs no map.
    map: Option<Vec<(usize, u32)>>,
}

impl Row {
    fn rect(&self, width: f64) -> Rect {
        Rect::new(self.x, self.y, width - PADDING, self.y + self.height)
    }

    /// The content offset of a place in the shown text.
    fn to_content(&self, shown: usize) -> u32 {
        let map = self.map.as_deref().unwrap_or(&[]);
        let at = map.partition_point(|(start, _)| *start <= shown).saturating_sub(1);
        map.get(at).map_or(0, |(_, content)| *content)
    }

    fn to_shown(&self, content: u32) -> usize {
        let map = self.map.as_deref().unwrap_or(&[]);
        let at = map.partition_point(|(_, start)| *start < content);
        map.get(at).or(map.last()).map_or(0, |(shown, _)| *shown)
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
    /// What the last save said.
    status: String,
    /// The column that Up and Down try to keep.
    column: Option<f32>,
}

impl FolioView {
    pub fn new(editor: Editor, path: Option<PathBuf>) -> Self {
        FolioView {
            editor,
            path,
            rows: Vec::new(),
            bars: Vec::new(),
            width: 0.0,
            height: 0.0,
            status: String::new(),
            column: None,
        }
    }

    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    fn text_layout(
        fcx: &mut FontContext,
        lcx: &mut LayoutContext<BrushIndex>,
        text: &str,
        size: f32,
        styles: &[Styled],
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
            if range.start < range.end && range.end <= text.len() {
                builder.push(style.clone(), range.clone());
            }
        }
        let mut layout = builder.build(text);
        layout.break_all_lines(Some(width.max(40.0) as f32));
        layout.align(None, TextAlign::Start, TextAlignOptions::default());
        layout
    }

    /// Lay out every block again.
    fn rebuild(&mut self, fcx: &mut FontContext, lcx: &mut LayoutContext<BrushIndex>) {
        let tree = self.editor.doc().tree();
        let mut rows = Vec::new();
        let mut bars = Vec::new();
        let mut y = PADDING;
        self.walk(&tree.blocks, PADDING, &mut y, &mut rows, &mut bars, fcx, lcx);
        self.rows = rows;
        self.bars = bars;
        self.height = y + PADDING;
    }

    #[allow(clippy::too_many_arguments)]
    fn walk(
        &self,
        nodes: &[Node],
        left: f64,
        y: &mut f64,
        rows: &mut Vec<Row>,
        bars: &mut Vec<Bar>,
        fcx: &mut FontContext,
        lcx: &mut LayoutContext<BrushIndex>,
    ) {
        let schema = self.editor.doc().schema().clone();
        let focused = self.editor.buffer().map(|buffer| buffer.block().clone());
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
                layout: None,
                marker: None,
                task: None,
                map: None,
            };
            if let Some(checked) = node.attrs.get(attr::CHECKED).filter(|_| is_item) {
                row.task = Some(checked == &AttrValue::Bool(true));
            } else if is_item {
                let marker = if ordered { format!("{number}.") } else { "•".to_owned() };
                let dim = (0..marker.len(), StyleProperty::Brush(BrushIndex(DIM)));
                row.marker = Some(Self::text_layout(fcx, lcx, &marker, FONT_SIZE, &[dim], INDENT * 3.0));
            }
            let text_kind = schema.spec(&node.kind).text;
            if text_kind == TextKind::None {
                row.height = if node.kind == kind::DIVIDER { 17.0 } else { 0.0 };
            } else {
                let size = match node.attrs.get(attr::LEVEL) {
                    Some(AttrValue::Int(level)) if node.kind == kind::HEADING => {
                        HEADING_SIZES[(*level).clamp(1, 6) as usize - 1]
                    }
                    _ => FONT_SIZE,
                };
                let mut styles: Vec<Styled> = Vec::new();
                let buffer = self.editor.buffer().filter(|_| focused.as_ref() == Some(&node.id));
                let text = match buffer {
                    Some(buffer) => {
                        let parsed = buffer.parsed();
                        for (unit, source) in parsed.content.units().iter().zip(parsed.map.sources()) {
                            mark_styles(unit.marks, source.clone(), &mut styles);
                        }
                        for construct in &parsed.constructs {
                            let dim = StyleProperty::Brush(BrushIndex(DIM));
                            match construct.kind {
                                ConstructKind::Atom(_) => {
                                    styles.push((
                                        construct.range.clone(),
                                        StyleProperty::Brush(BrushIndex(LINK)),
                                    ));
                                }
                                _ => styles.extend(
                                    construct.markers.iter().map(|range| (range.clone(), dim.clone())),
                                ),
                            }
                        }
                        buffer.text().to_owned()
                    }
                    None => {
                        let (text, map) = shown(&node.text, &mut styles);
                        row.map = Some(map);
                        text
                    }
                };
                if node.kind == kind::HEADING {
                    styles.push((0..text.len(), StyleProperty::FontWeight(FontWeight::BOLD)));
                }
                if text_kind == TextKind::Plain {
                    styles.push((0..text.len(), monospace()));
                }
                let layout = Self::text_layout(fcx, lcx, &text, size, &styles, self.width - x - PADDING);
                row.height = f64::from(layout.height());
                row.layout = Some(layout);
            }
            *y += row.height;
            let has_own_line = row.height > 0.0;
            rows.push(row);
            if !node.children.is_empty() {
                if has_own_line {
                    *y += GAP / 2.0;
                }
                let inner = if node.kind == kind::QUOTE { left + INDENT * 0.75 } else { x };
                self.walk(&node.children, inner, y, rows, bars, fcx, lcx);
                *y -= GAP;
            }
            if node.kind == kind::QUOTE {
                bars.push(Bar { x: left + 4.0, top, bottom: *y });
            }
            *y += if is_item { GAP / 2.0 } else { GAP };
            *y += if is_item { GAP / 2.0 } else { 0.0 };
        }
    }

    fn row_of(&self, id: &BlockId) -> Option<usize> {
        self.rows.iter().position(|row| &row.id == id)
    }

    /// Where a position is in the text its block shows.
    fn shown_offset(&self, row: &Row, position: &Position) -> usize {
        match self.editor.buffer().filter(|buffer| buffer.block() == &row.id) {
            Some(buffer) => buffer.parsed().map.to_buffer(position.offset, position.affinity),
            None => row.to_shown(position.offset),
        }
    }

    /// The document position of a place in the text a block shows.
    fn position(&self, row: &Row, shown: usize) -> Position {
        match self.editor.buffer().filter(|buffer| buffer.block() == &row.id) {
            Some(buffer) => buffer.position(shown.min(buffer.text().len())),
            None => Position::new(row.id.clone(), row.to_content(shown), Affinity::After),
        }
    }

    /// The caret in widget coordinates.
    fn caret_rect(&self) -> Option<Rect> {
        let buffer = self.editor.buffer()?;
        let row = &self.rows[self.row_of(buffer.block())?];
        let layout = row.layout.as_ref()?;
        let cursor = Cursor::from_byte_index(layout, buffer.selection().head, Default::default());
        Some(bounding_box_to_rect(cursor.geometry(layout, 1.5)) + Vec2::new(row.x, row.y))
    }

    /// The block and the place in its text under a point.
    fn hit(&self, point: Point) -> Option<(usize, usize)> {
        let texts = || self.rows.iter().enumerate().filter(|(_, row)| row.layout.is_some());
        let (index, row) =
            texts().find(|(_, row)| point.y < row.y + row.height).or_else(|| texts().next_back())?;
        let layout = row.layout.as_ref()?;
        let cursor = Cursor::from_point(layout, (point.x - row.x) as f32, (point.y - row.y) as f32);
        Some((index, cursor.index()))
    }

    /// Put the head of the selection at a place in a block. With `extend`
    /// the anchor stays.
    fn select_at(&mut self, row: usize, shown: usize, extend: bool) {
        let head = self.position(&self.rows[row], shown);
        let anchor = match self.editor.selection() {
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
        let Some(layout) = row.layout.as_ref() else { return };
        let shown = Cursor::from_point(layout, x - row.x as f32, (y - row.y) as f32).index();
        self.select_at(target, shown, extend);
    }

    fn save(&mut self) {
        let Some(path) = &self.path else {
            self.status = "No file to save to".to_owned();
            return;
        };
        self.status = match save(path, &self.editor.doc().tree().to_blocks()) {
            Ok(()) => format!("Saved {}", path.display()),
            Err(error) => error.to_string(),
        };
    }

    /// Handle a key. Returns whether it meant something.
    fn key(&mut self, key: &Key, shift: bool, command: bool) -> bool {
        let keep_column = matches!(key, Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown));
        if !keep_column {
            self.column = None;
        }
        let done = match key {
            Key::Character(c) if command => match c.to_lowercase().as_str() {
                "b" => self.editor.toggle_mark(mark::STRONG).map(drop),
                "i" => self.editor.toggle_mark(mark::EM).map(drop),
                "e" => self.editor.toggle_mark(mark::CODE).map(drop),
                "a" => self.editor.select_all(),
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
            Key::Named(NamedKey::Backspace) => self.editor.backspace(),
            Key::Named(NamedKey::Delete) => self.editor.delete(),
            Key::Named(NamedKey::Tab) if shift => self.editor.outdent(),
            Key::Named(NamedKey::Tab) => self.editor.indent(),
            Key::Named(NamedKey::ArrowLeft) => self.editor.move_caret(false, shift),
            Key::Named(NamedKey::ArrowRight) => self.editor.move_caret(true, shift),
            Key::Named(NamedKey::ArrowUp) if command => self.editor.move_up(),
            Key::Named(NamedKey::ArrowDown) if command => self.editor.move_down(),
            Key::Named(NamedKey::ArrowUp) => {
                let before = self.editor.selection();
                self.move_vertically(false, shift);
                // The same at the top: Up on the first line of code that
                // opens the document makes room above it.
                let stuck = !shift && self.editor.selection() == before && self.editor.in_first_block();
                let in_code = self.editor.buffer().and_then(|buffer| self.editor.doc().kind(buffer.block()));
                if stuck && in_code.as_deref() == Some(kind::CODE_BLOCK) {
                    self.editor.open_above()
                } else {
                    Ok(())
                }
            }
            Key::Named(NamedKey::ArrowDown) => {
                let before = self.editor.selection();
                self.move_vertically(true, shift);
                // Down on the last line of code at the end of the document
                // has nowhere to go, so it opens a paragraph below.
                let stuck = !shift && self.editor.selection() == before && self.editor.in_last_block();
                let in_code = self.editor.buffer().and_then(|buffer| self.editor.doc().kind(buffer.block()));
                if stuck && in_code.as_deref() == Some(kind::CODE_BLOCK) {
                    self.editor.exit_block()
                } else {
                    Ok(())
                }
            }
            Key::Named(key @ (NamedKey::Home | NamedKey::End)) => {
                let Some(buffer) = self.editor.buffer() else { return false };
                let line = buffer.text();
                let head = buffer.selection().head;
                let head = match key {
                    NamedKey::Home => line[..head].rfind('\n').map_or(0, |at| at + 1),
                    _ => line[head..].find('\n').map_or(line.len(), |at| head + at),
                };
                let anchor = if shift { buffer.selection().anchor } else { head };
                self.editor.set_selection(BufferSelection { anchor, head })
            }
            _ => return false,
        };
        if let Err(error) = done {
            self.status = error.to_string();
        }
        true
    }

    /// After a change: lay out again and keep the caret on the screen.
    fn changed(&mut self, ctx: &mut EventCtx<'_>) {
        let (fcx, lcx) = ctx.text_contexts();
        self.rebuild(fcx, lcx);
        if let Some(caret) = self.caret_rect() {
            ctx.request_scroll_to(caret.inflate(0.0, 24.0));
        }
        ctx.request_layout();
        ctx.request_render();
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

fn monospace() -> StyleProperty<'static, BrushIndex> {
    StyleProperty::FontStack(FontStack::Single(FontFamily::Generic(GenericFamily::Monospace)))
}

/// The styles that show a set of marks over a range.
fn mark_styles(marks: &folio_model::Marks, range: Range<usize>, styles: &mut Vec<Styled>) {
    for name in marks.keys() {
        let style = match name.as_str() {
            mark::STRONG => StyleProperty::FontWeight(FontWeight::BOLD),
            mark::EM => StyleProperty::FontStyle(FontStyle::Italic),
            mark::STRIKE => StyleProperty::Strikethrough(true),
            mark::CODE => monospace(),
            mark::LINK => StyleProperty::Brush(BrushIndex(LINK)),
            _ => continue,
        };
        styles.push((range.clone(), style));
    }
}

/// The text a block shows when the caret is elsewhere: its content with an
/// atom written as a label. Returns the text and the map between the two.
fn shown(content: &Inline, styles: &mut Vec<Styled>) -> (String, Vec<(usize, u32)>) {
    let mut text = String::new();
    let mut map = Vec::new();
    let mut offset = 0;
    for span in content.spans() {
        let start = text.len();
        match span {
            Span::Text { text: part, .. } => {
                for c in part.chars() {
                    map.push((text.len(), offset));
                    text.push(c);
                    offset += c.len_utf8() as u32;
                }
            }
            Span::Atom { atom, .. } => {
                map.push((text.len(), offset));
                let label =
                    ["label", "target", "alt", "src", "source"].iter().find_map(|key| atom.attrs.get(*key));
                text.push_str(label.map_or(atom.kind.as_str(), String::as_str));
                offset += 1;
                styles.push((start..text.len(), StyleProperty::Brush(BrushIndex(LINK))));
            }
        }
        mark_styles(span.marks(), start..text.len(), styles);
    }
    map.push((text.len(), offset));
    (text, map)
}

impl Widget for FolioView {
    type Action = NoAction;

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
                if let Some((row, shown)) = self.hit(point) {
                    self.column = None;
                    self.select_at(row, shown, state.modifiers.shift());
                    self.changed(ctx);
                }
                ctx.request_focus();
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
            TextEvent::Keyboard(event) if event.state == KeyState::Down => {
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
            // Composed text arrives whole. Showing it while it is being
            // composed comes with the text input slice.
            TextEvent::Ime(Ime::Commit(text)) | TextEvent::ClipboardPaste(text) => {
                if let Err(error) = self.editor.insert(text) {
                    self.status = error.to_string();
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
            let anchor_at = (anchor, self.shown_offset(&self.rows[anchor], &selection.anchor));
            let head_at = (head, self.shown_offset(&self.rows[head], &selection.head));
            let (start, end) = if anchor_at <= head_at { (anchor_at, head_at) } else { (head_at, anchor_at) };
            for (index, row) in self.rows.iter().enumerate().take(end.0 + 1).skip(start.0) {
                let Some(layout) = row.layout.as_ref() else { continue };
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
                let side = 13.0;
                let top = row.y + (f64::from(FONT_SIZE) * 1.5 - side) / 2.0;
                let frame = Rect::new(row.x - side - 9.0, top, row.x - 9.0, top + side).to_rounded_rect(3.0);
                if checked {
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        Color::from_rgb8(0x1f, 0x5f, 0xd0),
                        None,
                        &frame,
                    );
                    let origin = Vec2::new(frame.rect().x0, top);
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
            if let Some(layout) = &row.layout {
                render_text(scene, Affine::translate((row.x, row.y)), layout, &brushes, true);
            }
        }
        if focused && let Some(caret) = self.caret_rect() {
            fill(scene, Color::from_rgb8(0x1f, 0x5f, 0xd0), caret);
        }
    }

    fn accessibility_role(&self) -> Role {
        Role::Document
    }

    fn accessibility(&mut self, _ctx: &mut AccessCtx<'_>, _props: &PropertiesRef<'_>, node: &mut AccessNode) {
        // The tree of blocks and text runs comes with the accessibility
        // slice. Until then a reader gets the plain text.
        let text: Vec<String> = self.editor.doc().tree().iter().map(|node| node.text.plain_text()).collect();
        node.set_value(text.join("\n"));
        if !self.status.is_empty() {
            node.set_description(self.status.clone());
        }
    }

    fn children_ids(&self) -> ChildrenIds {
        ChildrenIds::new()
    }
}
