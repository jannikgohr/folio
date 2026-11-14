//! The Folio editor as a Masonry widget.
//!
//! The widget scrolls its own content, so it knows which blocks are on the
//! screen. Only those get a Parley layout. Every other block has a height:
//! the one measured when it was last on the screen, or an estimate. A
//! layout is kept until its block's shown text, styles or width change.
//!
//! The block with the caret shows the markers of the constructs the
//! selection touches, every other block shows its content formatted. See
//! [`view`].

mod view;

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use folio_editor::{
    Assets, BufferSelection, Checker, CompletionMenu, CompletionSource, Editor, FindBar, Formula,
    Highlighter, InputState, LinkPopover, MathRenderer, Picture, Selection, Severity, SoftKeyboard,
    TableAxis, TableMenu, Token, ToolbarItem,
};
use folio_markdown::{Syntax, attr};
use folio_model::{
    Affinity, AttrValue, BlockId, Doc, IdMap, Inline, MarkValue, Node, Origin, Parent, Position, Schema,
    TextKind, kind, mark,
};
use masonry::accesskit::{Node as AccessNode, NodeId, Role, TextSelection, Toggled};
use masonry::core::keyboard::{Key, KeyState, NamedKey};
use masonry::core::{
    AccessCtx, AccessEvent, BoxConstraints, BrushIndex, ChildrenIds, EventCtx, Ime, LayoutCtx, MutateCtx,
    PaintCtx, PointerButton, PointerButtonEvent, PointerEvent, PointerScrollEvent, PointerType,
    PointerUpdate, PropertiesMut, PropertiesRef, RegisterCtx, ScrollDelta, TextEvent, UpdateCtx, Widget,
    WidgetId, WidgetMut, render_text,
};
use masonry::dpi::PhysicalPosition;
use masonry::kurbo::{Affine, BezPath, Line, Point, Rect, Size, Stroke, Vec2};
use masonry::parley::style::{FontFamily, FontStack, FontStyle, FontWeight, GenericFamily, LineHeight};
use masonry::parley::{
    Cursor, FontContext, InlineBox, Layout, LayoutAccessibility, LayoutContext, PositionedLayoutItem,
    StyleProperty,
};
use masonry::peniko::{Blob, Brush, Color, Fill, ImageAlphaType, ImageData, ImageFormat};
use masonry::util::bounding_box_to_rect;
use masonry::vello::Scene;
use masonry::{TextAlign, TextAlignOptions};

pub use view::{Embed, Shown, Style};

const PADDING: f64 = 32.0;
const INDENT: f64 = 26.0;
const GAP: f64 = 10.0;
const FONT_SIZE: f32 = 16.0;
const LINE: f64 = FONT_SIZE as f64 * 1.5;
const HEADING_SIZES: [f32; 6] = [30.0, 25.0, 21.0, 18.0, 16.0, 16.0];
/// How far beyond the screen blocks are laid out, so that a scroll or a
/// caret movement finds its next block ready.
const MARGIN: f64 = 600.0;
const SCROLLBAR: f64 = 10.0;
/// The space between the text of a table cell and the lines around it.
const CELL_PAD: f64 = 8.0;

const DIM: usize = 1;
const LINK: usize = 2;

fn brushes() -> [Brush; 8] {
    [
        Color::from_rgb8(0x22, 0x24, 0x2a).into(),
        Color::from_rgb8(0xa0, 0xa4, 0xad).into(),
        Color::from_rgb8(0x1f, 0x5f, 0xd0).into(),
        // The colors of code, in the order of `token_brush`.
        Color::from_rgb8(0xa6, 0x26, 0xa4).into(),
        Color::from_rgb8(0x2f, 0x86, 0x3d).into(),
        Color::from_rgb8(0x8a, 0x8f, 0x98).into(),
        Color::from_rgb8(0xb7, 0x6b, 0x01).into(),
        Color::from_rgb8(0x0b, 0x6e, 0x99).into(),
    ]
}

fn token_brush(token: Token) -> usize {
    match token {
        Token::Keyword => 3,
        Token::String => 4,
        Token::Comment => 5,
        Token::Number => 6,
        Token::Name => 7,
    }
}

/// What the widget tells its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolioAction {
    /// The document changed or was saved. `unsaved` says whether it differs
    /// from the file, and `message` what a save reported.
    Status { unsaved: bool, message: Option<String> },
    /// A link was activated with Ctrl and a click.
    OpenLink(String),
    /// What the document gained since the last one of these, for the
    /// other replicas. Only a view that was asked to share sends it, see
    /// [`FolioView::with_sharing`].
    Update(Vec<u8>),
}

/// What a soft keyboard sends to the view, see
/// [`FolioView::with_keyboard`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyboardInput {
    /// The text around the caret as the keyboard now has it.
    Text(InputState),
    /// A key the keyboard sends as such, since no change of the text
    /// says the same: Backspace at the start of a block, for one.
    Key(SoftKey),
}

/// The keys of a soft keyboard that are not text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoftKey {
    Backspace,
    Delete,
    Enter,
    Tab,
    Left,
    Right,
    Up,
    Down,
}

/// What [`FolioView::changed`] needs from the pass it runs in: an event,
/// or a call of the host.
trait Pass {
    fn text_contexts(&mut self) -> (&mut FontContext, &mut LayoutContext<BrushIndex>);
    /// Lay out, draw and describe again.
    fn request_all(&mut self);
    /// The scale of the window, where the pass knows it.
    fn scale(&self) -> Option<f64>;
    fn set_ime_area(&mut self, area: Rect);
    fn set_clipboard(&mut self, text: String);
    fn submit(&mut self, action: FolioAction);
}

macro_rules! pass {
    ($ctx:ty, $scale:expr) => {
        impl Pass for $ctx {
            fn text_contexts(&mut self) -> (&mut FontContext, &mut LayoutContext<BrushIndex>) {
                <$ctx>::text_contexts(self)
            }

            fn request_all(&mut self) {
                self.request_layout();
                self.request_render();
                self.request_accessibility_update();
            }

            fn scale(&self) -> Option<f64> {
                #[allow(clippy::redundant_closure_call, reason = "one line per context")]
                $scale(self)
            }

            fn set_ime_area(&mut self, area: Rect) {
                <$ctx>::set_ime_area(self, area);
            }

            fn set_clipboard(&mut self, text: String) {
                <$ctx>::set_clipboard(self, text);
            }

            fn submit(&mut self, action: FolioAction) {
                self.submit_action::<FolioAction>(action);
            }
        }
    };
}

pass!(EventCtx<'_>, |ctx: &EventCtx<'_>| Some(ctx.get_scale_factor()));
pass!(MutateCtx<'_>, |_| None);
pass!(UpdateCtx<'_>, |_| None);

/// A finger on the screen.
struct Touch {
    start: Point,
    last: Point,
    /// When the finger was last seen, in nanoseconds.
    time: u64,
    /// How fast the finger moves down the screen, in pixels a second.
    speed: f64,
    /// How long the finger has rested where it came down, in seconds.
    rested: f64,
    doing: Gesture,
    /// How far above the finger the selection ends while it is dragged.
    /// A handle hangs below its line, and the finger is on the handle.
    lift: f64,
}

/// What a finger is doing.
#[derive(Clone, Copy, PartialEq)]
enum Gesture {
    /// Nothing yet. It becomes a tap, a scroll or a long press.
    Resting,
    Scrolling,
    /// Dragging the head of the selection: after a long press, or by a
    /// handle.
    Selecting,
}

/// How far a finger may slip and still tap.
const SLOP: f64 = 10.0;
/// How long a finger rests before it selects the word under it.
const LONG_PRESS: f64 = 0.45;
/// The radius of a selection handle.
const KNOB: f64 = 9.0;

/// What stands in front of a list item.
#[derive(Clone, Copy, PartialEq)]
enum Marker {
    None,
    Bullet,
    Number(i64),
    Task(bool),
}

/// One block and where it is in the document, top to bottom. Every block
/// has a row, whether it is on the screen or not.
struct Row {
    id: BlockId,
    x: f64,
    /// The top edge, counted from the top of the document.
    y: f64,
    height: f64,
    /// How wide the block's text may be.
    width: f64,
    /// The block is a table cell. Cells of one row stand side by side.
    cell: bool,
    /// The block is a formula on lines of its own.
    math: bool,
    /// How the text is aligned in its width: `l`, `c`, `r` or `-`.
    align: char,
    text: TextKind,
    /// The block's content, to make what it shows without the tree.
    content: Inline,
    /// Code, raw source and frontmatter stand on a shaded background.
    shaded: bool,
    /// The info string of a code block, for the highlighter.
    info: Option<String>,
    divider: bool,
    marker: Marker,
    /// The level of a heading.
    level: Option<usize>,
}

impl Row {
    fn rect(&self, width: f64) -> Rect {
        Rect::new(self.x, self.y, width - PADDING, self.y + self.height)
    }

    /// Where the box of a task is drawn.
    fn task_box(&self) -> Rect {
        let side = 13.0;
        let top = self.y + (LINE - side) / 2.0;
        Rect::new(self.x - side - 9.0, top, self.x - 9.0, top + side)
    }

    fn font_size(&self) -> f32 {
        self.level.map_or(FONT_SIZE, |level| HEADING_SIZES[level - 1])
    }
}

/// A block that is laid out: on the screen or close to it.
struct Laid {
    /// What the layout was made from.
    key: u64,
    /// What the block shows and how that maps to its source: the buffer
    /// for the block with the caret, the content for the others.
    shown: Shown,
    layout: Layout<BrushIndex>,
    /// The bullet or number of a list item.
    marker: Option<Layout<BrushIndex>>,
    /// The pictures of the block: where each is in the layout, and its
    /// pixels.
    pictures: Vec<(Rect, ImageData)>,
}

/// What placing the blocks of a document gives.
struct Placed {
    rows: Vec<Row>,
    bars: Vec<Bar>,
    grids: Vec<Grid>,
}

/// The lines of a table.
struct Grid {
    table: BlockId,
    x: f64,
    width: f64,
    columns: usize,
    /// The cells of each row of the table, as a range of rows.
    bands: Vec<Range<usize>>,
}

/// The formulas drawn so far, by what they are, the size of the text and
/// the scale of the screen.
type Formulas = HashMap<(Embed, u32, u32), Result<Formula, String>>;

/// A block that stands on lines of its own, in the document: where its
/// handle goes and where a dragged block can be dropped.
struct Spot {
    id: BlockId,
    x: f64,
    top: f64,
    bottom: f64,
    /// How far left of `x` the handle stands, past a bullet or the
    /// handles of a table.
    gutter: f64,
    /// The height of the first line, which the handle is centered on.
    line: f64,
}

/// A block that is being dragged by its handle.
struct BlockDrag {
    id: BlockId,
    from: Point,
    /// The pointer went far enough for this to be a drag and not a click.
    moved: bool,
    /// The block it would be dropped next to, and whether behind it.
    target: Option<(BlockId, bool)>,
}

/// A button of the selection toolbar: what it is, whether the selection
/// has its mark, and where it is in the widget.
type Button = (ToolbarItem, bool, Rect);

/// The handle of a row or a column of a table: a small bar next to the
/// table that opens a menu.
#[derive(Clone, Debug, PartialEq)]
struct Handle {
    table: BlockId,
    axis: TableAxis,
    index: usize,
}

/// A vertical bar in front of a quote, from its first row to its last.
struct Bar {
    x: f64,
    first: usize,
    last: usize,
}

/// The editor widget. It owns the editing session.
pub struct FolioView {
    editor: Editor,
    /// Where Ctrl+S writes the document.
    path: Option<PathBuf>,
    rows: Vec<Row>,
    /// Where each block's row is.
    index: IdMap<usize>,
    bars: Vec<Bar>,
    grids: Vec<Grid>,
    /// The shape of the document the rows were made from, see
    /// [`folio_model::Changes`].
    shape: u64,
    laid: IdMap<Laid>,
    /// The measured height of every block that was laid out at the current
    /// width.
    heights: IdMap<f64>,
    size: Size,
    /// The height of the whole document.
    height: f64,
    /// How far the document is scrolled.
    scroll: f64,
    /// The next layout brings the caret onto the screen.
    follow_caret: bool,
    /// Where on the scrollbar thumb a drag took hold.
    thumb_grip: Option<f64>,
    /// The column that Up and Down try to keep.
    column: Option<f32>,
    /// Text an input method is composing, and the caret inside it.
    preedit: Option<(String, usize)>,
    /// A keyboard that edits the text itself, and the text it holds as
    /// far as this view knows.
    keyboard: Option<Box<dyn SoftKeyboard>>,
    keyboard_state: Option<InputState>,
    /// The version of the document that was last saved or loaded.
    saved: u64,
    /// The view hands what the document gains to the host.
    sharing: bool,
    /// When the file was last written, as far as this view knows: by its
    /// own save, or by someone else whose change it took in or told the
    /// user about.
    on_disk: Option<std::time::SystemTime>,
    unsaved: bool,
    /// What Ctrl+C or Ctrl+X took, until the event handler hands it on.
    copied: Option<String>,
    actions: Vec<FolioAction>,
    /// The find bar, while it is open. It takes the keyboard.
    find: Option<FindBar>,
    /// What the host offers for wikilinks and mentions, and the menu that
    /// shows it.
    source: Option<Box<dyn CompletionSource>>,
    menu: CompletionMenu,
    /// The first item the completion menu shows.
    menu_first: std::cell::Cell<usize>,
    /// The menu of a row or a column of a table, and the handle it hangs
    /// on.
    table_menu: TableMenu,
    menu_handle: Option<Handle>,
    /// The table under the pointer, which shows its handles.
    hover_table: Option<BlockId>,
    /// The block under the pointer, which shows its handle, and the block
    /// that is being dragged by its handle.
    hover_block: Option<BlockId>,
    block_drag: Option<BlockDrag>,
    /// The finger on the screen, and how fast the document still glides
    /// after one let go, in pixels a second.
    touch: Option<Touch>,
    glide: f64,
    /// The selection was made by touch and shows a handle at each end.
    handles: bool,
    /// What the system covers of the view at its top and bottom: bars,
    /// and the soft keyboard.
    insets: (f64, f64),
    /// Where the selection toolbar stays while its buttons are used.
    /// A button changes the text, which moves the caret, and a toolbar
    /// that followed it would slip away from under the pointer.
    toolbar_pin: Option<Point>,
    /// The popover that edits the address of a link.
    link: LinkPopover,
    /// The pointer is held down in the text, so a selection is in the
    /// making and the toolbar waits.
    dragging: bool,
    /// What colors code blocks, if the host has something.
    highlighter: Option<Box<dyn Highlighter>>,
    /// What checks prose as it is typed, and the text of each block as it
    /// was when it was last checked.
    checker: Option<Box<dyn Checker>>,
    /// Where pictures come from, and the ones that were drawn, by `src`.
    /// Each keeps the pixels it was made from, to notice new ones.
    assets: Option<Box<dyn Assets>>,
    images: HashMap<Embed, (Picture, ImageData)>,
    /// What draws formulas, and what it made of each so far.
    math: Option<Box<dyn MathRenderer>>,
    formulas: RefCell<Formulas>,
    /// How many pixels of the screen one unit is.
    scale: f32,
    checked: IdMap<u64>,
    /// The accessibility node of each block on the screen, and Parley's
    /// record of the text runs below it.
    access: HashMap<BlockId, (NodeId, LayoutAccessibility)>,
    /// How many layouts had to be made since the last event. Tests read
    /// this.
    laid_out: usize,
}

impl FolioView {
    pub fn new(editor: Editor, path: Option<PathBuf>) -> Self {
        let saved = editor.doc().version();
        let on_disk = path.as_deref().and_then(written);
        FolioView {
            editor,
            path,
            sharing: false,
            on_disk,
            rows: Vec::new(),
            index: IdMap::default(),
            bars: Vec::new(),
            grids: Vec::new(),
            shape: u64::MAX,
            laid: IdMap::default(),
            heights: IdMap::default(),
            size: Size::ZERO,
            height: 0.0,
            scroll: 0.0,
            follow_caret: true,
            thumb_grip: None,
            column: None,
            preedit: None,
            keyboard: None,
            keyboard_state: None,
            saved,
            unsaved: false,
            copied: None,
            actions: Vec::new(),
            find: None,
            source: None,
            highlighter: None,
            checker: None,
            assets: None,
            images: HashMap::new(),
            math: None,
            formulas: RefCell::default(),
            scale: 1.0,
            checked: IdMap::default(),
            menu: CompletionMenu::default(),
            menu_first: std::cell::Cell::new(0),
            table_menu: TableMenu::default(),
            menu_handle: None,
            hover_table: None,
            hover_block: None,
            block_drag: None,
            touch: None,
            glide: 0.0,
            handles: false,
            insets: (0.0, 0.0),
            toolbar_pin: None,
            link: LinkPopover::default(),
            dragging: false,
            access: HashMap::new(),
            laid_out: 0,
        }
    }

    /// Offer completions for `[[` and `@` from what the host knows.
    pub fn with_completions(mut self, source: impl CompletionSource + 'static) -> Self {
        self.source = Some(Box::new(source));
        self
    }

    /// Color code blocks with the host's highlighter.
    pub fn with_highlighter(mut self, highlighter: impl Highlighter + 'static) -> Self {
        self.highlighter = Some(Box::new(highlighter));
        self
    }

    /// Check prose with the host's checker. Blocks are checked when they
    /// come onto the screen and again when their text changes.
    pub fn with_checker(mut self, checker: impl Checker + 'static) -> Self {
        self.checker = Some(Box::new(checker));
        self
    }

    /// Show the pictures of images. The host decodes them and says how a
    /// note refers to a file it was asked to keep.
    pub fn with_assets(mut self, assets: impl Assets + 'static) -> Self {
        self.assets = Some(Box::new(assets));
        self
    }

    /// Say what the system covers of the view at its top and at its
    /// bottom, in the units of the layout: the status bar, the navigation
    /// bar, the soft keyboard. The text keeps clear of both, and the
    /// caret stays above the keyboard.
    pub fn set_insets(this: &mut WidgetMut<'_, Self>, top: f64, bottom: f64) {
        let view = &mut *this.widget;
        let insets = (top.max(0.0), bottom.max(0.0));
        if view.insets == insets {
            return;
        }
        // The rows start further down, so they are placed again. What
        // is on the screen moves down with them.
        view.scroll -= insets.0 - view.insets.0;
        view.insets = insets;
        view.shape = u64::MAX;
        view.follow_caret = true;
        this.ctx.request_layout();
        this.ctx.request_render();
        this.ctx.request_accessibility_update();
    }

    /// The caret in widget coordinates, when its block is laid out.
    pub fn caret_rect_on_screen(&self) -> Option<Rect> {
        self.caret_rect()
    }

    /// The handles at the two ends of a selection that was made by touch,
    /// in widget coordinates: first the one at the anchor, then the one
    /// at the head.
    pub fn selection_handle_rects(&self) -> Option<(Rect, Rect)> {
        let selection = self.editor.selection().filter(|selection| self.handles && !selection.is_caret())?;
        let knob = |position: &Position| {
            let end = self.position_rect(position)?;
            let center = Point::new(end.center().x, end.y1 + KNOB);
            Some(Rect::from_center_size(center, (KNOB * 2.0, KNOB * 2.0)))
        };
        Some((knob(&selection.anchor)?, knob(&selection.head)?))
    }

    /// Where a position of the document is on the screen, as the caret
    /// would stand there. `None` when its block is not laid out.
    fn position_rect(&self, position: &Position) -> Option<Rect> {
        let row = &self.rows[self.row_of(&position.block)?];
        let laid = self.laid.get(&row.id)?;
        let index = self.shown_offset(row, laid, position);
        let cursor = Cursor::from_byte_index(&laid.layout, index, Default::default());
        Some(bounding_box_to_rect(cursor.geometry(&laid.layout, 1.5)) + Vec2::new(row.x, row.y - self.scroll))
    }

    /// A finger came down.
    fn touch_down(&mut self, ctx: &mut EventCtx<'_>, point: Point, time: u64) {
        self.glide = 0.0;
        let (mut doing, mut lift) = (Gesture::Resting, 0.0);
        if let Some((anchor, head)) = self.selection_handle_rects() {
            let reach = |knob: Rect| knob.inflate(KNOB, KNOB).contains(point);
            // The end that is taken becomes the head, which a drag moves.
            if !reach(head)
                && reach(anchor)
                && let Some(selection) = self.editor.selection()
            {
                let turned = Selection { anchor: selection.head, head: selection.anchor };
                let _ = self.editor.select(&turned);
            }
            if reach(head) || reach(anchor) {
                doing = Gesture::Selecting;
                lift = KNOB + LINE / 2.0;
                self.dragging = true;
            }
        }
        self.touch = Some(Touch { start: point, last: point, time, speed: 0.0, rested: 0.0, doing, lift });
        // The frames count how long the finger rests.
        ctx.request_anim_frame();
        ctx.request_render();
    }

    /// The finger moved.
    fn touch_move(&mut self, ctx: &mut EventCtx<'_>, point: Point, time: u64) {
        let Some(touch) = &mut self.touch else { return };
        if touch.doing == Gesture::Resting && (point - touch.start).hypot() > SLOP {
            touch.doing = Gesture::Scrolling;
        }
        let by = point.y - touch.last.y;
        let seconds = time.saturating_sub(touch.time) as f64 / 1e9;
        if seconds > 0.0 {
            // Smoothed, since single moves jitter.
            touch.speed = touch.speed * 0.4 + (by / seconds) * 0.6;
        }
        (touch.last, touch.time) = (point, time);
        match touch.doing {
            Gesture::Resting => {}
            Gesture::Scrolling => {
                self.toolbar_pin = None;
                self.scroll = (self.scroll - by).clamp(0.0, self.max_scroll());
                self.refresh(ctx);
            }
            Gesture::Selecting => {
                // After a long press the word stays as it is until the
                // finger really moves.
                let (lift, still) = (touch.lift, (point - touch.start).hypot() <= SLOP);
                let above = Point::new(point.x, point.y - lift);
                if let Some((row, shown)) = self.hit(above).filter(|_| lift > 0.0 || !still) {
                    let before = self.editor.selection();
                    self.select_at(row, shown, true);
                    if self.editor.selection() != before {
                        self.settle(ctx);
                    }
                }
            }
        }
    }

    /// The finger went up.
    fn touch_up(&mut self, ctx: &mut EventCtx<'_>) {
        let Some(touch) = self.touch.take() else { return };
        self.dragging = false;
        match touch.doing {
            Gesture::Resting => self.tap(ctx, touch.start),
            // The document glides on and slows down.
            Gesture::Scrolling if touch.speed.abs() > 200.0 => {
                self.glide = touch.speed.clamp(-6000.0, 6000.0);
                ctx.request_anim_frame();
            }
            Gesture::Scrolling | Gesture::Selecting => {}
        }
        ctx.request_render();
    }

    /// A tap: what a click does, and the keyboard comes up.
    fn tap(&mut self, ctx: &mut EventCtx<'_>, point: Point) {
        // A tap on a link follows it, unless the caret is already in its
        // block, where a tap places the caret to edit it.
        let link = self.hit(point).filter(|(row, _)| !self.is_focused(&self.rows[*row]));
        let on_panel = [self.link_panel(), self.toolbar().map(|(panel, _)| panel)]
            .into_iter()
            .flatten()
            .any(|panel| panel.contains(point));
        if let Some(href) = link.and_then(|(row, shown)| self.link_at(row, shown)).filter(|_| !on_panel) {
            self.actions.push(FolioAction::OpenLink(href));
            self.changed(ctx);
            return;
        }
        self.press(ctx, point, false, false, 1);
        // A press may have taken hold of something. A tap holds nothing.
        self.block_drag = None;
        self.thumb_grip = None;
        self.dragging = false;
        // A tap in the text leaves a caret, and with it no handles.
        self.handles &= self.editor.selection().is_some_and(|selection| !selection.is_caret());
        if let Some(keyboard) = &self.keyboard {
            keyboard.show(true);
        }
        ctx.request_render();
    }

    /// The finger rested long enough: select the word under it.
    fn long_press(&mut self, ctx: &mut impl Pass) {
        let Some(touch) = &mut self.touch else { return };
        touch.doing = Gesture::Selecting;
        let start = touch.start;
        let Some((row, shown)) = self.hit(start) else { return };
        self.select_at(row, shown, false);
        let selected = self.editor.select_word();
        self.report(selected);
        self.handles = true;
        self.dragging = true;
        self.settle(ctx);
    }

    /// Take text from a keyboard that edits it itself, as the soft
    /// keyboards of Android do. The view tells the keyboard what text
    /// stands around the caret. What the keyboard makes of it goes into
    /// [`FolioView::keyboard_input`].
    pub fn with_keyboard(mut self, keyboard: impl SoftKeyboard + 'static) -> Self {
        self.keyboard = Some(Box::new(keyboard));
        self
    }

    /// Take in what the soft keyboard did.
    pub fn keyboard_input(this: &mut WidgetMut<'_, Self>, input: KeyboardInput) {
        let view = &mut *this.widget;
        match input {
            KeyboardInput::Text(state) => view.keyboard_text(state),
            KeyboardInput::Key(key) => {
                let key = Key::Named(match key {
                    SoftKey::Backspace => NamedKey::Backspace,
                    SoftKey::Delete => NamedKey::Delete,
                    SoftKey::Enter => NamedKey::Enter,
                    SoftKey::Tab => NamedKey::Tab,
                    SoftKey::Left => NamedKey::ArrowLeft,
                    SoftKey::Right => NamedKey::ArrowRight,
                    SoftKey::Up => NamedKey::ArrowUp,
                    SoftKey::Down => NamedKey::ArrowDown,
                });
                view.key(&key, false, false, false);
            }
        }
        view.changed(&mut this.ctx);
    }

    /// The text the keyboard edits: the address in the link popover, what
    /// the find bar looks for, or else the block under the caret.
    fn input_field(&self) -> Option<InputState> {
        let line = |text: &str| InputState {
            text: text.to_owned(),
            selection: BufferSelection::caret(text.len()),
            composing: None,
        };
        match &self.find {
            _ if self.link.is_open() => Some(line(&self.link.href)),
            Some(bar) if bar.in_replacement => Some(line(&bar.replacement)),
            Some(bar) => Some(line(&bar.query)),
            None => self.editor.input_state(),
        }
    }

    /// Take over the text of the keyboard.
    fn keyboard_text(&mut self, state: InputState) {
        // A keyboard also answers a new text with what it composes of
        // it. Only a change takes the handles of a selection away.
        let same = |now: InputState| now.text == state.text && now.selection == state.selection;
        if !self.input_field().is_some_and(same) {
            self.handles = false;
        }
        // A field of one line is typed at its end. What the keyboard
        // changed is taken from where the two texts part.
        let retype = |old: &str| {
            let same = old.chars().zip(state.text.chars()).take_while(|(a, b)| a == b).count();
            (old.chars().count() - same, state.text.chars().skip(same).collect::<String>())
        };
        if self.link.is_open() {
            let (back, text) = retype(&self.link.href);
            (0..back).for_each(|_| self.link.backspace());
            self.link.insert(&text);
        } else if let Some(bar) = &mut self.find {
            let (back, text) = retype(if bar.in_replacement { &bar.replacement } else { &bar.query });
            (0..back).for_each(|_| bar.backspace(&self.editor));
            bar.insert(&text, &self.editor);
        } else {
            let applied = self.editor.apply_input(&state).map(drop);
            self.report(applied);
        }
        // The keyboard holds this now. Where the view made something
        // else of it, `changed` says so.
        self.keyboard_state = Some(state);
    }

    /// Tell the keyboard when the text around the caret is no longer
    /// what it holds.
    fn sync_keyboard(&mut self) {
        let Some(keyboard) = &self.keyboard else { return };
        let Some(now) = self.input_field() else { return };
        let held = self.keyboard_state.as_ref();
        if held.is_some_and(|held| held.text == now.text && held.selection == now.selection) {
            return;
        }
        keyboard.update(&now);
        self.keyboard_state = Some(now);
    }

    /// The part of the caret's block that the soft keyboard is still
    /// composing, in bytes of the buffer. The view underlines it.
    pub fn composing(&self) -> Option<Range<usize>> {
        // A keyboard that is shown a caret at the head of a selection
        // may compose the word there. With the selection on the screen
        // that line would only confuse.
        let caret = self.editor.selection().is_some_and(|selection| selection.is_caret());
        let open = self.link.is_open() || self.find.is_some() || !caret;
        self.keyboard_state.as_ref().filter(|_| !open)?.composing.clone().filter(|range| !range.is_empty())
    }

    /// Send every change of the document to the host as a
    /// [`FolioAction::Update`], for it to pass on to other replicas. What
    /// comes back from them goes into [`FolioView::apply_update`].
    pub fn with_sharing(mut self) -> Self {
        self.sharing = true;
        self.editor.doc().share_updates();
        self
    }

    /// Take in an update from another replica.
    pub fn apply_update(this: &mut WidgetMut<'_, Self>, update: &[u8]) {
        let view = &mut *this.widget;
        let applied = view.editor.apply_update(update).map(drop);
        view.report(applied);
        if view.editor.selection().is_none() {
            // A replica that started empty has no caret yet.
            let tree = view.editor.doc().tree();
            let schema = view.editor.doc().schema().clone();
            let first = tree.iter().find(|node| schema.spec(&node.kind).text != TextKind::None);
            if let Some(first) = first {
                let _ = view.editor.focus(&Position::new(first.id.clone(), 0, Affinity::After));
            }
        }
        view.sync_keyboard();
        this.ctx.request_layout();
        this.ctx.request_render();
        this.ctx.request_accessibility_update();
    }

    /// Draw formulas with the host's renderer. Without one a formula
    /// shows its source.
    pub fn with_math(mut self, math: impl MathRenderer + 'static) -> Self {
        self.math = Some(Box::new(math));
        self
    }

    /// Where the pictures on the screen are, in widget coordinates.
    pub fn picture_rects(&self) -> Vec<Rect> {
        let shift = |row: &Row| Vec2::new(row.x, row.y - self.scroll);
        self.rows
            .iter()
            .filter_map(|row| Some((row, self.laid.get(&row.id)?)))
            .flat_map(|(row, laid)| laid.pictures.iter().map(move |(rect, _)| *rect + shift(row)))
            .collect()
    }

    /// The styles of every block that is laid out, top to bottom.
    pub fn shown_styles(&self) -> Vec<&[(Range<usize>, Style)]> {
        self.rows
            .iter()
            .filter_map(|row| self.laid.get(&row.id))
            .map(|laid| laid.shown.styles.as_slice())
            .collect()
    }

    /// The completion menu.
    pub fn menu(&self) -> &CompletionMenu {
        &self.menu
    }

    /// Where the completion menu is in the widget and how tall one of its
    /// items is, while it is open.
    pub fn menu_rect(&self) -> Option<(Rect, f64)> {
        self.menu_panel().map(|(panel, row, _)| (panel, row))
    }

    /// The handle of the block under the pointer, in widget coordinates.
    pub fn block_handle_rect(&self) -> Option<Rect> {
        let id = self.hover_block.as_ref()?;
        self.spots().iter().find(|spot| &spot.id == id).map(|spot| self.handle_rect(spot))
    }

    /// The popover that edits the address of a link.
    pub fn link_popover(&self) -> &LinkPopover {
        &self.link
    }

    /// Where the link popover is in the widget, while it is open.
    pub fn link_popover_rect(&self) -> Option<Rect> {
        self.link_panel()
    }

    /// The buttons of the selection toolbar and where they are in the
    /// widget. Empty while there is no toolbar.
    pub fn toolbar_rects(&self) -> Vec<(ToolbarItem, Rect)> {
        self.toolbar().map_or_else(Vec::new, |(_, buttons)| {
            buttons.into_iter().map(|(item, _, rect)| (item, rect)).collect()
        })
    }

    /// The menu of a row or a column of a table.
    pub fn table_menu(&self) -> &TableMenu {
        &self.table_menu
    }

    /// Where the handles of the tables are that show them, in widget
    /// coordinates: the rows first, then the columns.
    pub fn table_handle_rects(&self) -> Vec<(TableAxis, usize, Rect)> {
        self.handles().into_iter().map(|(handle, rect)| (handle.axis, handle.index, rect)).collect()
    }

    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    /// The text of every block that is laid out, top to bottom.
    pub fn shown_texts(&self) -> Vec<&str> {
        self.rows
            .iter()
            .filter_map(|row| self.laid.get(&row.id))
            .map(|laid| laid.shown.text.as_str())
            .collect()
    }

    /// How many blocks had to be laid out again since the last event.
    pub fn laid_out(&self) -> usize {
        self.laid_out
    }

    /// How many blocks have a layout right now.
    pub fn laid_count(&self) -> usize {
        self.laid.len()
    }

    /// The find bar, while it is open.
    pub fn find_bar(&self) -> Option<&FindBar> {
        self.find.as_ref()
    }

    /// How far the document is scrolled, in pixels.
    pub fn scroll(&self) -> f64 {
        self.scroll
    }

    fn text_layout(
        fcx: &mut FontContext,
        lcx: &mut LayoutContext<BrushIndex>,
        text: &str,
        size: f32,
        styles: &[(Range<usize>, Style)],
        width: f64,
    ) -> Layout<BrushIndex> {
        Self::text_layout_with(fcx, lcx, text, size, styles, width, &[])
    }

    /// The same with boxes in the text, each at a byte offset with a width
    /// and a height. They are numbered in the order given.
    fn text_layout_with(
        fcx: &mut FontContext,
        lcx: &mut LayoutContext<BrushIndex>,
        text: &str,
        size: f32,
        styles: &[(Range<usize>, Style)],
        width: f64,
        boxes: &[(usize, f32, f32)],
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
                Style::Code(token) => StyleProperty::Brush(BrushIndex(token_brush(*token))),
            };
            builder.push(property, range.clone());
        }
        for (id, (index, width, height)) in boxes.iter().enumerate() {
            let index = (*index).min(text.len());
            builder.push_inline_box(InlineBox { id: id as u64, index, width: *width, height: *height });
        }
        let mut layout = builder.build(text);
        layout.break_all_lines(Some(width.max(40.0) as f32));
        layout.align(None, TextAlign::Start, TextAlignOptions::default());
        layout
    }

    /// A guess at the height of a block that was never on the screen: its
    /// characters at an average width, broken into lines.
    fn estimate(node: &Node, text: TextKind, size: f32, width: f64) -> f64 {
        let line = f64::from(size) * 1.5;
        let lines = match text {
            TextKind::None => return 0.0,
            // Code does not wrap much, so its lines are its line breaks.
            TextKind::Plain => node.text.plain_text().lines().count().max(1) as f64,
            TextKind::Rich => {
                let per_line = (width / (f64::from(size) * 0.5)).max(8.0);
                (f64::from(node.text.len()) / per_line).ceil().max(1.0)
            }
        };
        lines * line
    }

    /// Place every block: one row each, top to bottom. Heights are the
    /// measured ones where there are any.
    fn place(&self, nodes: &[Node], left: f64, y: &mut f64, placed: &mut Placed, schema: &Schema) {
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
            let text = schema.spec(&node.kind).text;
            let level = (node.kind == kind::HEADING).then(|| match node.attrs.get(attr::LEVEL) {
                Some(AttrValue::Int(level)) => (*level).clamp(1, 6) as usize,
                _ => 1,
            });
            let mut row = Row {
                id: node.id.clone(),
                x,
                y: *y,
                height: 0.0,
                width: self.size.width - x - PADDING - SCROLLBAR,
                cell: false,
                math: node.kind == kind::MATH,
                align: '-',
                text,
                content: node.text.clone(),
                shaded: matches!(
                    node.kind.as_str(),
                    kind::CODE_BLOCK | kind::MATH | kind::OPAQUE | kind::FRONTMATTER
                ),
                info: (node.kind == kind::CODE_BLOCK).then(|| match node.attrs.get(attr::INFO) {
                    Some(AttrValue::Str(info)) => info.clone(),
                    _ => String::new(),
                }),
                divider: node.kind == kind::DIVIDER,
                marker: match node.attrs.get(attr::CHECKED) {
                    _ if !is_item => Marker::None,
                    Some(checked) => Marker::Task(checked == &AttrValue::Bool(true)),
                    None if ordered => Marker::Number(number),
                    None => Marker::Bullet,
                },
                level,
            };
            row.height = match self.heights.get(&node.id) {
                Some(height) => *height,
                None if row.divider => 17.0,
                None => Self::estimate(node, text, row.font_size(), self.size.width - x - PADDING),
            };
            *y += row.height;
            let has_own_line = row.height > 0.0;
            let first = placed.rows.len();
            let width = row.width;
            placed.rows.push(row);
            if node.kind == kind::TABLE {
                // The cells of a row stand side by side, in columns of one
                // width. A row is as tall as its tallest cell.
                let columns = node.children.iter().map(|row| row.children.len()).max().unwrap_or(0).max(1);
                let column = width / columns as f64;
                let mut grid = Grid { table: node.id.clone(), x, width, columns, bands: Vec::new() };
                let aligns: Vec<char> = match node.attrs.get(attr::ALIGN) {
                    Some(AttrValue::Str(align)) => align.chars().collect(),
                    _ => Vec::new(),
                };
                let plain = |id: &BlockId, y: f64| Row {
                    id: id.clone(),
                    x,
                    y,
                    height: 0.0,
                    width,
                    cell: false,
                    math: false,
                    align: '-',
                    text: TextKind::None,
                    content: Inline::new(),
                    shaded: false,
                    info: None,
                    divider: false,
                    marker: Marker::None,
                    level: None,
                };
                for table_row in &node.children {
                    placed.rows.push(plain(&table_row.id, *y));
                    let start = placed.rows.len();
                    let mut tallest = LINE;
                    for (index, cell) in table_row.children.iter().enumerate() {
                        let cell_width = column - CELL_PAD * 2.0;
                        let height = match self.heights.get(&cell.id) {
                            Some(height) => *height,
                            None => Self::estimate(cell, TextKind::Rich, FONT_SIZE, cell_width),
                        };
                        tallest = tallest.max(height);
                        placed.rows.push(Row {
                            x: x + column * index as f64 + CELL_PAD,
                            y: *y + CELL_PAD,
                            height,
                            width: cell_width,
                            cell: true,
                            align: aligns.get(index).copied().unwrap_or('-'),
                            text: TextKind::Rich,
                            content: cell.text.clone(),
                            ..plain(&cell.id, 0.0)
                        });
                    }
                    grid.bands.push(start..placed.rows.len());
                    *y += tallest + CELL_PAD * 2.0;
                }
                placed.grids.push(grid);
                *y += GAP;
                continue;
            }
            if !node.children.is_empty() {
                if has_own_line {
                    *y += GAP / 2.0;
                }
                let inner = if node.kind == kind::QUOTE { left + INDENT * 0.75 } else { x };
                self.place(&node.children, inner, y, placed, schema);
                *y -= GAP;
            }
            if node.kind == kind::QUOTE {
                placed.bars.push(Bar { x: left + 4.0, first, last: placed.rows.len() - 1 });
            }
            *y += GAP;
        }
    }

    /// The picture for something in the text, with how many of its pixels
    /// make one unit of the text. An image has its own size. A formula is
    /// drawn once for each text size and then kept.
    fn picture(&self, embed: &Embed, size: f32) -> Result<Formula, String> {
        match embed {
            Embed::Image(src) => {
                let picture = self.assets.as_ref().and_then(|assets| assets.picture(src));
                picture.map(|picture| Formula { picture, scale: 1.0, descent: 0.0 }).ok_or_else(String::new)
            }
            Embed::Math { latex, display } => {
                let math = self.math.as_ref().ok_or_else(String::new)?;
                let mut formulas = self.formulas.borrow_mut();
                // Every key typed in a formula makes a new one.
                if formulas.len() > 512 {
                    formulas.clear();
                }
                formulas
                    .entry((embed.clone(), size.to_bits(), self.scale.to_bits()))
                    .or_insert_with(|| math.render(latex, *display, size, self.scale))
                    .clone()
            }
        }
    }

    /// What a block shows right now.
    fn shown(&self, row: &Row) -> Shown {
        let buffer = self.editor.buffer().filter(|buffer| buffer.block() == &row.id);
        let size = row.font_size();
        let has_picture = |embed: &Embed| self.picture(embed, size).is_ok();
        let mut shown = match (buffer, row.text) {
            // A formula shows its picture, and its source while the caret
            // is in it or the picture cannot be made.
            (_, _) if row.math && self.math.is_some() => {
                let latex =
                    buffer.map_or_else(|| row.content.plain_text(), |buffer| buffer.text().to_owned());
                let embed = Embed::Math { latex, display: true };
                let problem = self.picture(&embed, size).err();
                let Embed::Math { latex, .. } = &embed else { unreachable!() };
                Shown::of_formula(latex, buffer.is_some(), problem.as_deref())
            }
            (Some(buffer), TextKind::Rich) => Shown::of_buffer_with(
                buffer.text(),
                buffer.parsed(),
                buffer.selection().range(),
                &has_picture,
            ),
            (Some(buffer), _) => Shown::of_plain(buffer.text()),
            (None, TextKind::Rich) => Shown::of_content_with(&row.content, &has_picture),
            (None, _) => Shown::of_plain(&row.content.plain_text()),
        };
        if let (Some(buffer), Some((preedit, _))) = (buffer, &self.preedit) {
            shown.compose(buffer.selection().head, preedit);
        }
        if let (Some(_), Some(composing)) = (buffer, self.composing()) {
            let (start, end) = (shown.to_shown(composing.start), shown.to_shown(composing.end));
            shown.styles.push((start..end, Style::Composing));
        }
        if row.level.is_some() {
            shown.styles.push((0..shown.text.len(), Style::Bold));
        }
        if let (Some(highlighter), Some(info)) = (&self.highlighter, &row.info) {
            // Code is shown as it is, so the ranges fit the shown text.
            let mut end = 0;
            let mut tokens = highlighter.highlight(info, &shown.text);
            tokens.sort_by_key(|(range, _)| range.start);
            for (range, token) in tokens {
                let fits = range.start >= end
                    && range.end <= shown.text.len()
                    && shown.text.is_char_boundary(range.start)
                    && shown.text.is_char_boundary(range.end);
                if fits && !range.is_empty() {
                    end = range.end;
                    shown.styles.push((range, Style::Code(token)));
                }
            }
        }
        shown
    }

    fn max_scroll(&self) -> f64 {
        (self.height - self.size.height).max(0.0)
    }

    /// Read the tree and make a row for every block. This is the one step
    /// that costs time in proportion to the whole document, so it only runs
    /// when the shape of the document changed.
    fn read_tree(&mut self) {
        let tree = self.editor.doc().tree();
        let schema = self.editor.doc().schema().clone();
        let mut placed =
            Placed { rows: Vec::with_capacity(self.rows.len()), bars: Vec::new(), grids: Vec::new() };
        let mut y = PADDING + self.insets.0;
        self.place(&tree.blocks, PADDING, &mut y, &mut placed, &schema);
        let Placed { rows, bars, grids } = placed;
        self.grids = grids;
        self.index = rows.iter().enumerate().map(|(index, row)| (row.id.clone(), index)).collect();
        self.rows = rows;
        self.bars = bars;
        self.height = y + PADDING;
    }

    /// The first row that ends below `y`.
    fn row_at(&self, y: f64) -> usize {
        self.rows.partition_point(|row| row.y + row.height <= y)
    }

    /// Bring the rows up to date with the document and lay out the blocks
    /// on the screen. A block whose text, styles and width are as before
    /// keeps its layout.
    fn rebuild(&mut self, fcx: &mut FontContext, lcx: &mut LayoutContext<BrushIndex>) {
        // The block at the top of the screen stays where it is while the
        // heights above it turn from guesses into measurements.
        let anchor = self.rows.get(self.row_at(self.scroll)).map(|row| (row.id.clone(), row.y - self.scroll));

        let changes = self.editor.doc().take_changes();
        if changes.shape != self.shape {
            self.shape = changes.shape;
            self.read_tree();
        } else {
            // Only text changed. The rows stay, and the blocks get their
            // new text. The one with the caret shows its buffer anyway.
            for id in changes.texts {
                if let Some(index) = self.index.get(&id).copied()
                    && let Some(content) = self.editor.doc().inline(&id)
                {
                    self.rows[index].content = match self.rows[index].text {
                        TextKind::Rich => content,
                        _ => content.without_marks(),
                    };
                }
            }
        }
        let focused = self.editor.buffer().map(|buffer| buffer.block().clone());
        let caret_row = focused.as_ref().and_then(|id| self.row_of(id));

        let mut wanted: Vec<usize> = Vec::new();
        // Each round can turn guessed heights into measured ones, which
        // moves the blocks below. A few rounds settle any screen.
        for round in 0..4 {
            if let Some((id, offset)) = &anchor
                && let Some(index) = self.row_of(id)
            {
                self.scroll = self.rows[index].y - offset;
            }
            if self.follow_caret
                && let Some(row) = caret_row.map(|index| &self.rows[index])
            {
                // The exact place is only known once the row is laid out.
                let caret = self.caret_rect_in_document().unwrap_or(row.rect(self.size.width));
                let (top, bottom) = (caret.y0 - 24.0 - self.insets.0, caret.y1 + 24.0);
                if top < self.scroll {
                    self.scroll = top;
                } else if bottom > self.scroll + self.size.height {
                    self.scroll = bottom - self.size.height;
                }
            }
            self.scroll = self.scroll.clamp(0.0, self.max_scroll());

            let from = self.row_at(self.scroll - MARGIN);
            let to = self.rows.partition_point(|row| row.y <= self.scroll + self.size.height + MARGIN);
            wanted = (from..to).filter(|index| self.rows[*index].text != TextKind::None).collect();
            // The block with the caret and its neighbors are always laid
            // out: the caret has to be found, and Up and Down go there.
            if let Some(index) = caret_row {
                let texts = |index: &usize| self.rows[*index].text != TextKind::None;
                wanted.extend((0..index).rev().find(texts));
                wanted.push(index);
                wanted.extend((index + 1..self.rows.len()).find(texts));
            }
            wanted.sort_unstable();
            wanted.dedup();

            // The rows whose height turned out different, with the change.
            let mut grown: Vec<(usize, f64)> = Vec::new();
            for index in &wanted {
                let row = &self.rows[*index];
                let shown = self.shown(row);
                let width = row.width;
                let size = row.font_size();
                // The pictures in the text, each no wider than the text.
                let mut found: Vec<(usize, &Embed, Formula)> = Vec::new();
                for (index, embed) in &shown.pictures {
                    found.extend(self.picture(embed, size).ok().map(|picture| (*index, embed, picture)));
                }
                let boxes: Vec<(usize, f32, f32)> = found
                    .iter()
                    .map(|(index, _, formula)| {
                        let own =
                            f64::from(formula.picture.width.max(1)) / f64::from(formula.scale.max(0.01));
                        let scale = (width / own).min(1.0) / f64::from(formula.scale.max(0.01));
                        let size = |pixels: f64| (pixels * scale).max(1.0) as f32;
                        // The box stands on the line of the text. What
                        // hangs below that line is drawn below the box.
                        let above = f64::from(formula.picture.height) - f64::from(formula.descent.max(0.0));
                        (*index, size(f64::from(formula.picture.width)), size(above))
                    })
                    .collect();
                let mut hasher = DefaultHasher::new();
                (&shown.text, &shown.styles, size.to_bits(), width.to_bits(), row.align, shown.centered)
                    .hash(&mut hasher);
                for ((index, _, formula), (_, box_width, _)) in found.iter().zip(&boxes) {
                    (index, box_width.to_bits(), Arc::as_ptr(&formula.picture.rgba)).hash(&mut hasher);
                }
                let key = hasher.finish();
                if self.laid.get(&row.id).is_some_and(|laid| laid.key == key) {
                    continue;
                }
                self.laid_out += 1;
                let mut layout =
                    Self::text_layout_with(fcx, lcx, &shown.text, size, &shown.styles, width, &boxes);
                let align = match row.align {
                    _ if shown.centered => Some(TextAlign::Center),
                    'c' => Some(TextAlign::Center),
                    'r' => Some(TextAlign::End),
                    _ => None,
                };
                if let Some(align) = align {
                    layout.align(Some(width as f32), align, TextAlignOptions::default());
                }
                let marker = match row.marker {
                    Marker::Bullet => Some("•".to_owned()),
                    Marker::Number(number) => Some(format!("{number}.")),
                    Marker::None | Marker::Task(_) => None,
                }
                .map(|text| {
                    let dim = (0..text.len(), Style::Dim);
                    Self::text_layout(fcx, lcx, &text, FONT_SIZE, &[dim], INDENT * 3.0)
                });
                let height = f64::from(layout.height());
                self.heights.insert(row.id.clone(), height);
                if height != row.height {
                    grown.push((*index, height - row.height));
                }
                // Where the layout put each box, with the pixels for it.
                let mut pictures = Vec::new();
                for item in layout.lines().flat_map(|line| line.items()) {
                    let PositionedLayoutItem::InlineBox(placed) = item else { continue };
                    let Some((_, embed, formula)) = found.get(placed.id as usize) else { continue };
                    let (x, y) = (f64::from(placed.x), f64::from(placed.y));
                    // The whole picture, with what hangs below the box.
                    let shape = f64::from(formula.picture.height) / f64::from(formula.picture.width.max(1));
                    let rect =
                        Rect::new(x, y, x + f64::from(placed.width), y + f64::from(placed.width) * shape);
                    pictures.push((rect, image_data(&mut self.images, embed, &formula.picture)));
                }
                self.laid.insert(row.id.clone(), Laid { key, shown, layout, marker, pictures });
            }
            if grown.is_empty() || round == 3 {
                break;
            }
            if grown.iter().any(|(index, _)| self.rows[*index].cell) {
                // A cell that grew may make its whole row taller, which
                // moving the rows below it cannot say. Place them all again,
                // with the heights that are measured now.
                self.read_tree();
                continue;
            }
            // Move everything below a row that changed its height. This
            // touches each row once and nothing else, so it stays cheap in
            // a document of any size.
            let mut shift = 0.0;
            let mut changes = grown.iter().peekable();
            for index in grown[0].0..self.rows.len() {
                self.rows[index].y += shift;
                if let Some((_, by)) = changes.next_if(|(at, _)| *at == index) {
                    self.rows[index].height += by;
                    shift += by;
                }
            }
            self.height += shift;
        }
        let keep: Vec<&BlockId> = wanted.iter().map(|index| &self.rows[*index].id).collect();
        self.laid.retain(|id, _| keep.contains(&id));

        // Check the prose that is laid out and changed since its last check.
        if let Some(checker) = &self.checker {
            for index in &wanted {
                let id = &self.rows[*index].id;
                let Some(segment) = self.editor.segment(id) else {
                    self.checked.remove(id);
                    continue;
                };
                let mut hasher = DefaultHasher::new();
                segment.text.hash(&mut hasher);
                let text = hasher.finish();
                if self.checked.insert(id.clone(), text) != Some(text) {
                    let findings = checker.check(&segment);
                    self.editor.set_diagnostics(&segment, findings);
                }
            }
        }
        self.follow_caret = false;
    }

    fn row_of(&self, id: &BlockId) -> Option<usize> {
        self.index.get(id).copied()
    }

    fn is_focused(&self, row: &Row) -> bool {
        self.editor.buffer().is_some_and(|buffer| buffer.block() == &row.id)
    }

    /// Where a position is in the text its block shows.
    fn shown_offset(&self, row: &Row, laid: &Laid, position: &Position) -> usize {
        match self.editor.buffer().filter(|buffer| buffer.block() == &row.id) {
            Some(buffer) => {
                laid.shown.to_shown(buffer.parsed().map.to_buffer(position.offset, position.affinity))
            }
            None => laid.shown.to_shown(position.offset as usize),
        }
    }

    /// The document position of a place in the text a block shows.
    fn position(&self, row: &Row, laid: &Laid, shown: usize) -> Position {
        let source = laid.shown.to_source(shown);
        match self.editor.buffer().filter(|buffer| buffer.block() == &row.id) {
            Some(buffer) => buffer.position(source.min(buffer.text().len())),
            None => Position::new(row.id.clone(), source as u32, Affinity::After),
        }
    }

    /// The caret, counted from the top of the document.
    fn caret_rect_in_document(&self) -> Option<Rect> {
        let buffer = self.editor.buffer()?;
        let row = &self.rows[self.row_of(buffer.block())?];
        let laid = self.laid.get(&row.id)?;
        let composing = self.preedit.as_ref().map_or(0, |(_, caret)| *caret);
        let index = laid.shown.to_shown(buffer.selection().head) + composing;
        let cursor = Cursor::from_byte_index(&laid.layout, index, Default::default());
        Some(bounding_box_to_rect(cursor.geometry(&laid.layout, 1.5)) + Vec2::new(row.x, row.y))
    }

    /// The caret in widget coordinates.
    fn caret_rect(&self) -> Option<Rect> {
        Some(self.caret_rect_in_document()? - Vec2::new(0.0, self.scroll))
    }

    /// The block and the place in its text under a point of the widget.
    fn hit(&self, point: Point) -> Option<(usize, usize)> {
        let y = point.y + self.scroll;
        // The block the point is in, or the nearest one. Table cells stand
        // side by side, so both directions count.
        let away = |row: &Row| {
            let across = (row.x - point.x).max(point.x - (row.x + row.width)).max(0.0);
            let down = (row.y - y).max(y - (row.y + row.height)).max(0.0);
            // Being in the right line matters more than being in the
            // right column.
            down * 4.0 + across
        };
        let (index, row) = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| self.laid.contains_key(&row.id))
            .min_by(|(_, a), (_, b)| away(a).total_cmp(&away(b)))?;
        let layout = &self.laid.get(&row.id)?.layout;
        let cursor = Cursor::from_point(layout, (point.x - row.x) as f32, (y - row.y) as f32);
        Some((index, cursor.index()))
    }

    /// Put the head of the selection at a place in a block. With `extend`
    /// the anchor stays.
    fn select_at(&mut self, row: usize, shown: usize, extend: bool) {
        let row = &self.rows[row];
        let Some(laid) = self.laid.get(&row.id) else { return };
        let selection = self.editor.selection();
        // Inside the block with the caret the buffer is more exact than a
        // position: it tells the two sides of a marker apart.
        let within = selection.as_ref().is_some_and(|selection| selection.anchor.block == row.id);
        if self.is_focused(row) && (!extend || within) {
            let head = laid.shown.to_source(shown);
            let anchor = match self.editor.buffer() {
                Some(buffer) if extend => buffer.selection().anchor,
                _ => head,
            };
            let _ = self.editor.set_selection(BufferSelection { anchor, head });
            return;
        }
        let head = self.position(row, laid, shown);
        let anchor = match selection {
            Some(selection) if extend => selection.anchor,
            _ => head.clone(),
        };
        let _ = self.editor.select(&Selection { anchor, head });
    }

    /// Move the caret one line up or down, into the next block at the edge.
    fn move_vertically(&mut self, down: bool, extend: bool) {
        let Some(caret) = self.caret_rect_in_document() else { return };
        let Some(buffer) = self.editor.buffer() else { return };
        let Some(current) = self.row_of(buffer.block()) else { return };
        let x = *self.column.get_or_insert(caret.x0 as f32);
        let row = &self.rows[current];
        let y = if down { caret.y1 + 2.0 } else { caret.y0 - 2.0 };
        // A line further in the same block, if the caret gets anywhere
        // there. Below a formula or a picture there may be a line that
        // holds no place of its own.
        if y >= row.y && y < row.y + row.height {
            // Only the place counts, not which side of it the caret leans to.
            let head = |view: &Self| {
                view.editor.selection().map(|selection| (selection.head.block, selection.head.offset))
            };
            let before = head(self);
            if let Some(laid) = self.laid.get(&row.id) {
                let shown = Cursor::from_point(&laid.layout, x - row.x as f32, (y - row.y) as f32).index();
                self.select_at(current, shown, extend);
            }
            if head(self) != before {
                return;
            }
        }
        let row = &self.rows[current];
        let (target, y) = {
            // The nearest line of blocks above or below, and in it the
            // block under the caret. In a table that is the cell above or
            // below, not the next cell of the same row.
            let texts = || self.rows.iter().enumerate().filter(|(_, row)| self.laid.contains_key(&row.id));
            let beyond = |other: &Row| if down { other.y > row.y + 0.5 } else { other.y < row.y - 0.5 };
            let line = texts()
                .filter(|(_, other)| beyond(other))
                .map(|(_, other)| other.y)
                .min_by(|a, b| if down { a.total_cmp(b) } else { b.total_cmp(a) });
            let under = |other: &Row| {
                let x = f64::from(x);
                (other.x - x).max(x - (other.x + other.width)).max(0.0)
            };
            let next = line.and_then(|line| {
                texts()
                    .filter(|(_, other)| (other.y - line).abs() < 0.5)
                    .min_by(|(_, a), (_, b)| under(a).total_cmp(&under(b)))
            });
            match next {
                Some((index, row)) => (index, if down { row.y + 1.0 } else { row.y + row.height - 1.0 }),
                None => return,
            }
        };
        let row = &self.rows[target];
        let Some(laid) = self.laid.get(&row.id) else { return };
        let shown = Cursor::from_point(&laid.layout, x - row.x as f32, (y - row.y) as f32).index();
        self.select_at(target, shown, extend);
    }

    /// Move to the start or the end of the line the caret is on, as the
    /// line is broken on the screen.
    fn move_to_line_edge(&mut self, end: bool, extend: bool) {
        let Some(caret) = self.caret_rect_in_document() else { return };
        let Some(buffer) = self.editor.buffer() else { return };
        let Some(current) = self.row_of(buffer.block()) else { return };
        let row = &self.rows[current];
        let Some(laid) = self.laid.get(&row.id) else { return };
        let x = if end { f32::MAX } else { 0.0 };
        let y = (caret.y0 + caret.y1) / 2.0 - row.y;
        let shown = Cursor::from_point(&laid.layout, x, y as f32).index();
        self.select_at(current, shown, extend);
    }

    /// Move the caret by one screen, or as far as blocks are laid out.
    fn move_by_page(&mut self, down: bool, extend: bool) {
        let Some(caret) = self.caret_rect() else { return };
        let step = (self.size.height - LINE * 2.0).clamp(LINE, MARGIN);
        let y = (caret.y0 + caret.y1) / 2.0 + if down { step } else { -step };
        if let Some((row, shown)) = self.hit(Point::new(caret.x0, y)) {
            self.select_at(row, shown, extend);
        }
    }

    fn save(&mut self) {
        let message = match &self.path {
            None => "No file to save to".to_owned(),
            Some(path) => match self.editor.syntax().save(path, &self.editor.doc().tree().to_blocks()) {
                Ok(()) => {
                    self.saved = self.editor.doc().version();
                    self.on_disk = written(path);
                    self.unsaved = false;
                    format!("Saved {}", path.display())
                }
                Err(error) => error.to_string(),
            },
        };
        self.actions.push(FolioAction::Status { unsaved: self.unsaved, message: Some(message) });
    }

    /// Look whether another program wrote the file. If it did and there
    /// is nothing unsaved here, the document takes the file in: only what
    /// differs changes, and the caret stays in its text. With unsaved
    /// changes the document stays as it is and the user is told. Returns
    /// whether the document changed.
    fn follow_disk(&mut self) -> bool {
        let Some(path) = &self.path else { return false };
        let now = written(path);
        if now == self.on_disk || now.is_none() {
            return false;
        }
        self.on_disk = now;
        if self.editor.doc().version() != self.saved {
            let message = "The file changed on disk. Saving replaces it".to_owned();
            self.actions.push(FolioAction::Status { unsaved: true, message: Some(message) });
            return false;
        }
        let Ok(markdown) = std::fs::read_to_string(path) else { return false };
        let synced = self.editor.sync_markdown(&markdown);
        // What came from the file is not something to save.
        self.saved = self.editor.doc().version();
        match synced {
            Ok(true) => {
                let message = Some(format!("Reloaded {}", path.display()));
                self.actions.push(FolioAction::Status { unsaved: false, message });
                true
            }
            Ok(false) => false,
            Err(error) => {
                self.report(Err(error));
                false
            }
        }
    }

    /// The destination of the link at a place in a block.
    fn link_at(&self, row: usize, shown: usize) -> Option<String> {
        let row = &self.rows[row];
        let position = self.position(row, self.laid.get(&row.id)?, shown);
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

    fn report(&mut self, result: Result<(), folio_editor::EditorError>) {
        if let Err(error) = result {
            self.actions
                .push(FolioAction::Status { unsaved: self.unsaved, message: Some(error.to_string()) });
        }
    }

    /// Handle a key while the find bar is open. Returns `None` for a key
    /// the bar leaves to the document, such as undo.
    fn find_key(&mut self, key: &Key, shift: bool, command: bool, alt: bool) -> Option<bool> {
        let bar = self.find.as_mut()?;
        let done = match key {
            Key::Named(NamedKey::Escape) => {
                self.find = None;
                Ok(())
            }
            Key::Named(NamedKey::Enter) if command => bar.replace_all(&mut self.editor).map(drop),
            Key::Named(NamedKey::Enter) if bar.in_replacement && !shift => bar.replace(&mut self.editor),
            Key::Named(NamedKey::Enter) => bar.step(&mut self.editor, !shift),
            Key::Named(NamedKey::Tab) => {
                bar.in_replacement = !bar.in_replacement;
                Ok(())
            }
            Key::Named(NamedKey::Backspace) => {
                bar.backspace(&self.editor);
                Ok(())
            }
            // Alt with a letter switches an option, as the letters in the
            // bar say.
            Key::Character(c) if alt => {
                match c.to_lowercase().as_str() {
                    "c" => bar.options.case_sensitive ^= true,
                    "w" => bar.options.whole_word ^= true,
                    "r" => bar.options.regex ^= true,
                    "p" => bar.options.preserve_case ^= true,
                    _ => return Some(false),
                }
                bar.search(&self.editor);
                Ok(())
            }
            Key::Character(c) if command && c.eq_ignore_ascii_case("f") => Ok(()),
            Key::Character(_) if command => return None,
            Key::Character(text) => {
                bar.insert(text, &self.editor);
                Ok(())
            }
            _ => return Some(true),
        };
        self.report(done);
        Some(true)
    }

    /// Handle a key. Returns whether it meant something.
    fn key(&mut self, key: &Key, shift: bool, command: bool, alt: bool) -> bool {
        self.toolbar_pin = None;
        self.handles = false;
        if let Some(handled) = self.find_key(key, shift, command, alt) {
            return handled;
        }
        if self.link.is_open() {
            self.link_key(key, command);
            return true;
        }
        // The menu of a table takes the keys that walk it. Any other key
        // closes it and means what it always means.
        if self.table_menu.is_open() {
            match key {
                Key::Named(NamedKey::ArrowDown | NamedKey::ArrowUp) => {
                    self.table_menu.step(*key == Key::Named(NamedKey::ArrowDown));
                    return true;
                }
                Key::Named(NamedKey::Enter) => {
                    let picked = self.table_menu.commit(&mut self.editor);
                    self.report(picked);
                    self.menu_handle = None;
                    return true;
                }
                Key::Named(NamedKey::Escape) => {
                    self.close_table_menu();
                    return true;
                }
                _ => self.close_table_menu(),
            }
        }
        // An open menu takes the keys that walk it and pick from it.
        if self.menu.is_open() {
            let picked = match key {
                Key::Named(NamedKey::Escape) => {
                    self.menu.dismiss(&mut self.editor);
                    return true;
                }
                Key::Named(NamedKey::ArrowDown | NamedKey::ArrowUp) if !self.menu.items().is_empty() => {
                    self.menu.step(*key == Key::Named(NamedKey::ArrowDown));
                    return true;
                }
                Key::Named(NamedKey::Enter | NamedKey::Tab) if !self.menu.items().is_empty() => {
                    self.menu.commit(&mut self.editor).map(drop)
                }
                _ => Ok(()),
            };
            let was_pick = matches!(key, Key::Named(NamedKey::Enter | NamedKey::Tab));
            if was_pick && !self.menu.items().is_empty() {
                self.report(picked);
                return true;
            }
        }
        let keep_column = matches!(key, Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown));
        if !keep_column {
            self.column = None;
        }
        let in_code = |view: &Self| {
            let kind = view.editor.buffer().and_then(|buffer| view.editor.doc().kind(buffer.block()));
            matches!(kind.as_deref(), Some(kind::CODE_BLOCK | kind::MATH))
        };
        let done = match key {
            Key::Character(c) if command => match c.to_lowercase().as_str() {
                // Take the first fix of the finding at the caret.
                "." => match self.editor.diagnostic_at_caret() {
                    Some(found) => self.editor.apply_fix(&found, 0).map(drop),
                    None => Ok(()),
                },
                // A link over the selection, or the address of the link
                // at the caret.
                "k" => {
                    self.link.open(&self.editor);
                    Ok(())
                }
                "b" => self.editor.toggle_mark(mark::STRONG).map(drop),
                "i" => self.editor.toggle_mark(mark::EM).map(drop),
                "e" => self.editor.toggle_mark(mark::CODE).map(drop),
                "a" => self.editor.select_all(),
                "f" => {
                    // The bar starts with what is selected, if that is a
                    // piece of one line.
                    let selected = self.editor.selected_markdown();
                    let query = if selected.contains('\n') { String::new() } else { selected };
                    self.find = Some(FindBar::new(query, &self.editor));
                    Ok(())
                }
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
                // Up on the first line of code or in the first row of a
                // table that opens the document has nowhere to go, so it
                // makes room above.
                let stuck = !shift && self.editor.selection() == before && self.editor.in_first_block();
                if stuck && (in_code(self) || self.editor.in_table()) {
                    self.editor.open_above()
                } else {
                    Ok(())
                }
            }
            Key::Named(NamedKey::ArrowDown) => {
                let before = self.editor.selection();
                self.move_vertically(true, shift);
                // The same at the end of the document.
                let stuck = !shift && self.editor.selection() == before && self.editor.in_last_block();
                if stuck && (in_code(self) || self.editor.in_table()) {
                    self.editor.exit_block()
                } else {
                    Ok(())
                }
            }
            Key::Named(key @ (NamedKey::Home | NamedKey::End)) => {
                self.move_to_line_edge(*key == NamedKey::End, shift);
                Ok(())
            }
            Key::Named(key @ (NamedKey::PageUp | NamedKey::PageDown)) => {
                self.move_by_page(*key == NamedKey::PageDown, shift);
                Ok(())
            }
            _ => return false,
        };
        self.report(done);
        true
    }

    /// A press at a point of the widget: a click of the mouse, or a tap
    /// of a finger.
    fn press(&mut self, ctx: &mut EventCtx<'_>, point: Point, shift: bool, command: bool, count: u8) {
        self.column = None;
        self.preedit = None;
        // The scrollbar: a grip on the thumb, or a jump to the
        // place that was clicked.
        if point.x >= self.size.width - SCROLLBAR
            && let Some(thumb) = self.thumb()
        {
            let inside = thumb.y0 <= point.y && point.y <= thumb.y1;
            self.thumb_grip = Some(if inside { point.y - thumb.y0 } else { thumb.height() / 2.0 });
            self.drag_thumb(point.y);
            self.refresh(ctx);
            return;
        }
        // A press next to the link popover ends it. One on it
        // leaves it open, and one on the toolbar is for its
        // buttons. Neither touches the selection.
        if self.link.is_open() {
            if !self.link_panel().is_some_and(|panel| panel.contains(point)) {
                self.link.close();
            }
            self.changed(ctx);
            return;
        }
        if self.toolbar_press(point) {
            self.changed(ctx);
            return;
        }
        // Any other press lets the toolbar go back to the caret.
        self.toolbar_pin = None;
        // A click on an item of the completion menu picks it.
        // One on the frame of the menu does nothing, and one
        // anywhere else is a click in the text, which closes it.
        if let Some((panel, _, _)) = self.menu_panel()
            && panel.contains(point)
        {
            if let Some(index) = self.menu_item_at(point) {
                self.menu.highlight_at(index);
                let picked = self.menu.commit(&mut self.editor).map(drop);
                self.report(picked);
            }
            self.changed(ctx);
            return;
        }
        // The handle of a block: the start of a drag, or a click.
        if let Some(id) = self.hover_block.clone()
            && self.block_handle_rect().is_some_and(|rect| rect.inflate(4.0, 4.0).contains(point))
        {
            self.block_drag = Some(BlockDrag { id, from: point, moved: false, target: None });
            return;
        }
        // The handles of a table and the menu behind them.
        if self.table_press(point) {
            self.changed(ctx);
            return;
        }
        // A click on the box of a task ticks it.
        let in_document = point + Vec2::new(0.0, self.scroll);
        let task = self
            .rows
            .iter()
            .find(|row| matches!(row.marker, Marker::Task(_)) && row.task_box().contains(in_document));
        if let Some(id) = task.map(|row| row.id.clone()) {
            let toggled = self.editor.toggle_task(&id);
            self.report(toggled);
            self.changed(ctx);
            return;
        }
        let Some((row, shown)) = self.hit(point) else { return };
        if let Some(href) = self.link_at(row, shown).filter(|_| command) {
            self.actions.push(FolioAction::OpenLink(href));
            self.changed(ctx);
            return;
        }
        self.dragging = true;
        self.select_at(row, shown, shift);
        let _ = match count {
            2 => self.editor.select_word(),
            3 => self.editor.select_block(),
            _ => Ok(()),
        };
        self.changed(ctx);
    }

    /// After a change: lay out again, keep the caret on the screen and
    /// tell the host what happened.
    fn changed(&mut self, ctx: &mut impl Pass) {
        self.follow_caret = true;
        self.settle(ctx);
    }

    /// The same without bringing the caret onto the screen, for a change
    /// under a finger: the document stays where it is.
    fn settle(&mut self, ctx: &mut impl Pass) {
        if let Some(bar) = &mut self.find {
            // The document may have changed under the matches.
            bar.search(&self.editor);
        }
        // Without a host there is still the slash menu.
        struct Nothing;
        impl CompletionSource for Nothing {
            fn items(&self, _: folio_editor::TriggerKind, _: &str) -> Vec<folio_editor::CompletionItem> {
                Vec::new()
            }
        }
        self.menu.update(&self.editor, self.source.as_deref().unwrap_or(&Nothing));
        self.refresh(ctx);
        if let Some(caret) = self.caret_rect() {
            // The input method puts its window next to the caret.
            ctx.set_ime_area(caret);
        }
        if let Some(text) = self.copied.take() {
            ctx.set_clipboard(text);
        }
        if self.sharing {
            // What the others have not seen yet.
            let updates = self.editor.doc().take_updates();
            self.actions.extend(updates.into_iter().map(FolioAction::Update));
        }
        let unsaved = self.editor.doc().version() != self.saved;
        if unsaved != self.unsaved {
            self.unsaved = unsaved;
            self.actions.push(FolioAction::Status { unsaved, message: None });
        }
        for action in self.actions.drain(..) {
            ctx.submit(action);
        }
    }

    /// Lay out again and draw, without moving to the caret unless asked.
    /// The top and the bottom of each row of a table, in the document.
    fn bands(&self, grid: &Grid) -> Vec<(f64, f64)> {
        grid.bands
            .iter()
            .map(|band| {
                let top = self.rows.get(band.start).map_or(0.0, |cell| cell.y - CELL_PAD);
                let tallest = self.rows[band.clone()].iter().map(|cell| cell.height).fold(LINE, f64::max);
                (top, top + tallest + CELL_PAD * 2.0)
            })
            .collect()
    }

    /// The handles of the table with the caret and of the one under the
    /// pointer, with where they are in the widget.
    fn handles(&self) -> Vec<(Handle, Rect)> {
        let caret = self.editor.table_position().map(|position| position.table);
        let mut handles = Vec::new();
        for grid in &self.grids {
            let shows = Some(&grid.table) == caret.as_ref() || Some(&grid.table) == self.hover_table.as_ref();
            let bands = self.bands(grid);
            let (true, Some((top, _))) = (shows, bands.first()) else { continue };
            let handle = |axis, index| Handle { table: grid.table.clone(), axis, index };
            for (index, (band_top, band_bottom)) in bands.iter().enumerate() {
                let middle = (band_top + band_bottom) / 2.0 - self.scroll;
                let rect = Rect::new(grid.x - 13.0, middle - 10.0, grid.x - 5.0, middle + 10.0);
                handles.push((handle(TableAxis::Row, index), rect));
            }
            let column = grid.width / grid.columns as f64;
            for index in 0..grid.columns {
                let middle = grid.x + column * (index as f64 + 0.5);
                let y = top - self.scroll;
                let rect = Rect::new(middle - 14.0, y - 13.0, middle + 14.0, y - 5.0);
                handles.push((handle(TableAxis::Column, index), rect));
            }
        }
        handles
    }

    /// The table whose cells or handles are at a point of the widget.
    fn table_at(&self, point: Point) -> Option<BlockId> {
        self.grids.iter().find_map(|grid| {
            let bands = self.bands(grid);
            let (top, bottom) = (bands.first()?.0 - self.scroll, bands.last()?.1 - self.scroll);
            let area = Rect::new(grid.x - 18.0, top - 18.0, grid.x + grid.width, bottom);
            area.contains(point).then(|| grid.table.clone())
        })
    }

    /// The panel of the open table menu and the height of one item.
    fn table_menu_panel(&self) -> Option<(Rect, f64)> {
        let open = self.menu_handle.as_ref().filter(|_| self.table_menu.is_open())?;
        let (_, anchor) = self.handles().into_iter().find(|(handle, _)| handle == open)?;
        let (width, row) = (190.0_f64.min(self.size.width - 24.0), LINE + 4.0);
        let height = row * self.table_menu.items().len() as f64 + 8.0;
        let x = anchor.x0.min(self.size.width - width - 12.0).max(8.0);
        // Below the handle, or above it when there is no room below.
        let y = if anchor.y1 + height + 4.0 > self.size.height && anchor.y0 - height - 4.0 >= 0.0 {
            anchor.y0 - height - 4.0
        } else {
            anchor.y1 + 4.0
        };
        Some((Rect::new(x, y, x + width, y + height), row))
    }

    /// Whether the head of the selection stands behind its anchor.
    fn selects_forward(&self) -> bool {
        let Some(selection) = self.editor.selection() else { return true };
        if selection.anchor.block == selection.head.block {
            return selection.anchor.offset <= selection.head.offset;
        }
        self.row_of(&selection.anchor.block) <= self.row_of(&selection.head.block)
    }

    /// A panel of some size next to the caret: on the side the selection
    /// grew to, so that it does not cover what is selected, and on the
    /// other side where there is no room.
    fn panel_at_caret(&self, width: f64, height: f64) -> Option<Rect> {
        let caret = self.caret_rect()?;
        let x = (caret.x0 - width / 2.0).min(self.size.width - width - 12.0).max(8.0);
        // A handle hangs below the line, and the panel stays clear of it.
        let knob = if self.handles { KNOB * 2.0 + 4.0 } else { 0.0 };
        let (above, below) = (caret.y0 - height - 8.0, caret.y1 + knob + 8.0);
        let fits_below = below + height <= self.size.height;
        let y = if (self.selects_forward() && fits_below) || above < self.insets.0 { below } else { above };
        Some(Rect::new(x, y, x + width, y + height))
    }

    /// The selection toolbar: its panel and its buttons, each with
    /// whether the selection has its mark. `None` while something else
    /// has the stage or nothing is selected.
    fn toolbar(&self) -> Option<(Rect, Vec<Button>)> {
        let quiet = !self.dragging
            && self.find.is_none()
            && !self.link.is_open()
            && !self.menu.is_open()
            && !self.table_menu.is_open()
            && self.preedit.is_none();
        let items = self.editor.toolbar();
        if !quiet || items.is_empty() {
            return None;
        }
        let width_of = |item: ToolbarItem| if item == ToolbarItem::Link { 48.0 } else { 32.0 };
        let width: f64 = items.iter().map(|(item, _)| width_of(*item)).sum::<f64>() + 8.0;
        let panel = match self.toolbar_pin {
            Some(origin) => Rect::from_origin_size(origin, (width, 32.0)),
            None => self.panel_at_caret(width, 32.0)?,
        };
        let mut x = panel.x0 + 4.0;
        let buttons = items
            .into_iter()
            .map(|(item, active)| {
                let rect = Rect::new(x, panel.y0 + 4.0, x + width_of(item), panel.y1 - 4.0);
                x = rect.x1;
                (item, active, rect)
            })
            .collect();
        Some((panel, buttons))
    }

    /// The panel of the completion menu below the caret, the height of
    /// one item and the first item it shows. `None` while the menu is
    /// closed or has nothing to offer.
    fn menu_panel(&self) -> Option<(Rect, f64, usize)> {
        let items = self.menu.items();
        let caret = self.caret_rect().filter(|_| self.menu.is_open() && !items.is_empty())?;
        // The window of eight items moves only as far as it has to for
        // the highlighted one to be in it.
        let highlight = self.menu.highlight();
        let first = self.menu_first.get().clamp(highlight.saturating_sub(7), highlight);
        let first = first.min(items.len().saturating_sub(8));
        self.menu_first.set(first);
        let (width, row) = (280.0_f64.min(self.size.width - 24.0), LINE + 4.0);
        let x = caret.x0.min(self.size.width - width - 12.0).max(8.0);
        let height = row * items.len().min(8) as f64 + 8.0;
        // Above the caret when there is no room below.
        let y =
            if caret.y1 + height + 6.0 > self.size.height { caret.y0 - height - 6.0 } else { caret.y1 + 6.0 };
        Some((Rect::new(x, y, x + width, y + height), row, first))
    }

    /// The item of the completion menu at a point of the widget.
    fn menu_item_at(&self, point: Point) -> Option<usize> {
        let (panel, row, first) = self.menu_panel()?;
        if !panel.contains(point) {
            return None;
        }
        let index = first + ((point.y - panel.y0 - 4.0) / row).floor().max(0.0) as usize;
        (index < self.menu.items().len().min(first + 8)).then_some(index)
    }

    /// Where the link popover is while it is open.
    fn link_panel(&self) -> Option<Rect> {
        let width = 380.0_f64.min(self.size.width - 24.0);
        self.panel_at_caret(width, LINE * 2.0 + 12.0).filter(|_| self.link.is_open())
    }

    /// A press on the selection toolbar. Returns whether it was on it.
    fn toolbar_press(&mut self, point: Point) -> bool {
        let Some((panel, buttons)) = self.toolbar() else { return false };
        if !panel.contains(point) {
            return false;
        }
        self.toolbar_pin = Some(panel.origin());
        match buttons.into_iter().find(|(_, _, rect)| rect.contains(point)) {
            Some((ToolbarItem::Link, _, _)) => drop(self.link.open(&self.editor)),
            Some((item, _, _)) => {
                let toggled = self.editor.toggle_mark(item.mark()).map(drop);
                self.report(toggled);
            }
            None => {}
        }
        true
    }

    /// A key while the link popover is open. It takes them all.
    fn link_key(&mut self, key: &Key, command: bool) {
        let done = match key {
            Key::Named(NamedKey::Escape) => {
                self.link.close();
                Ok(())
            }
            Key::Named(NamedKey::Enter) => self.link.commit(&mut self.editor),
            // Without an address there is no link.
            Key::Named(NamedKey::Delete) => self.link.remove(&mut self.editor),
            Key::Named(NamedKey::Backspace) if command => {
                self.link.href.clear();
                Ok(())
            }
            Key::Named(NamedKey::Backspace) => {
                self.link.backspace();
                Ok(())
            }
            Key::Character(text) if !command => {
                self.link.insert(text);
                Ok(())
            }
            _ => Ok(()),
        };
        self.report(done);
    }

    /// The blocks on the screen that stand on lines of their own, top to
    /// bottom. A table is one of them and its cells are not.
    fn spots(&self) -> Vec<Spot> {
        let (top, bottom) = (self.scroll, self.scroll + self.size.height);
        let from = self.row_at(top);
        let to = self.rows.partition_point(|row| row.y <= bottom);
        let mut spots: Vec<Spot> = self.rows[from..to.max(from)]
            .iter()
            .filter(|row| !row.cell && (row.text != TextKind::None || row.divider))
            .map(|row| Spot {
                id: row.id.clone(),
                x: row.x,
                top: row.y,
                bottom: row.y + row.height,
                gutter: if row.marker == Marker::None { 6.0 } else { INDENT + 4.0 },
                line: if row.divider { row.height } else { f64::from(row.font_size()) * 1.5 },
            })
            .collect();
        for grid in &self.grids {
            let bands = self.bands(grid);
            let (Some(first), Some(last)) = (bands.first(), bands.last()) else { continue };
            if last.1 >= top && first.0 <= bottom {
                let line = first.1 - first.0;
                spots.push(Spot {
                    id: grid.table.clone(),
                    x: grid.x,
                    top: first.0,
                    bottom: last.1,
                    gutter: 17.0,
                    line,
                });
            }
        }
        spots.sort_by(|a, b| a.top.total_cmp(&b.top));
        spots
    }

    /// Where the handle of a block is in the widget.
    fn handle_rect(&self, spot: &Spot) -> Rect {
        let x = spot.x - spot.gutter;
        let middle = spot.top + spot.line / 2.0 - self.scroll;
        Rect::new(x - 10.0, middle - 9.0, x, middle + 9.0)
    }

    /// The block whose lines are at a height of the widget.
    fn block_at(&self, point: Point) -> Option<BlockId> {
        let y = point.y + self.scroll;
        self.spots()
            .into_iter()
            .find(|spot| spot.top - GAP / 2.0 <= y && y < spot.bottom + GAP / 2.0)
            .map(|spot| spot.id)
    }

    /// Where a dragged block would go: the block nearest to the pointer,
    /// and whether in front of it or behind it.
    fn drop_target(&self, block: &BlockId, point: Point) -> Option<(BlockId, bool)> {
        let y = point.y + self.scroll;
        let spots = self.spots();
        let distance = |spot: &Spot| (spot.top - y).max(y - spot.bottom).max(0.0);
        let nearest = spots.iter().min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
        let after = y > (nearest.top + nearest.bottom) / 2.0;
        self.editor.can_move_block_to(block, &nearest.id, after).then(|| (nearest.id.clone(), after))
    }

    /// The line that shows where a dragged block would go, in the widget.
    fn drop_line(&self) -> Option<Line> {
        let (target, after) = self.block_drag.as_ref()?.target.as_ref()?;
        let spots = self.spots();
        let at = spots.iter().position(|spot| &spot.id == target)?;
        let spot = &spots[at];
        let y = if *after {
            // Behind the block means behind what is below it as well,
            // and that is what stands further in.
            let below = spots[at + 1..].iter().take_while(|other| other.x > spot.x).last();
            below.map_or(spot.bottom, |last| last.bottom) + GAP / 2.0
        } else {
            spot.top - GAP / 2.0
        } - self.scroll;
        Some(Line::new((spot.x, y), (self.size.width - PADDING, y)))
    }

    fn close_table_menu(&mut self) {
        self.table_menu.close();
        self.menu_handle = None;
    }

    /// A press while a table menu may be open or a handle may be under the
    /// pointer. Returns whether the press was for one of them.
    fn table_press(&mut self, point: Point) -> bool {
        if let Some((panel, row)) = self.table_menu_panel() {
            if panel.contains(point) {
                let index = ((point.y - panel.y0 - 4.0) / row).floor().max(0.0) as usize;
                let picked = self.table_menu.pick(&mut self.editor, index);
                self.report(picked);
                self.menu_handle = None;
                return true;
            }
            self.close_table_menu();
        }
        let hit = self.handles().into_iter().find(|(_, rect)| rect.inflate(3.0, 3.0).contains(point));
        let Some((handle, _)) = hit else { return false };
        // The caret goes into the row or the column, and stays in its own
        // column or row when it is in this table already.
        let own = self.editor.table_position().filter(|position| position.table == handle.table);
        let (row, column) = match handle.axis {
            TableAxis::Row => (handle.index, own.map_or(0, |own| own.column)),
            TableAxis::Column => (own.map_or(0, |own| own.row), handle.index),
        };
        let there = self.editor.go_to_table_cell(&handle.table, row, column).unwrap_or(false);
        if there {
            self.table_menu.open(&self.editor, handle.axis);
            self.menu_handle = Some(handle);
        }
        true
    }

    fn refresh(&mut self, ctx: &mut impl Pass) {
        self.laid_out = 0;
        if let Some(scale) = ctx.scale() {
            self.scale = scale as f32;
        }
        // Before the text is laid out, since it underlines what the
        // keyboard composes.
        self.sync_keyboard();
        let (fcx, lcx) = ctx.text_contexts();
        self.rebuild(fcx, lcx);
        ctx.request_all();
    }

    /// The thumb of the scrollbar in widget coordinates, when the document
    /// is taller than the screen.
    fn thumb(&self) -> Option<Rect> {
        let room = self.max_scroll();
        if room <= 0.0 {
            return None;
        }
        let length = (self.size.height * self.size.height / self.height).max(32.0);
        let top = (self.size.height - length) * self.scroll / room;
        let x = self.size.width - SCROLLBAR + 2.0;
        Some(Rect::new(x, top + 2.0, self.size.width - 2.0, top + length - 2.0))
    }

    /// Scroll so that the grip on the thumb is at `y`.
    fn drag_thumb(&mut self, y: f64) {
        let (Some(grip), Some(thumb)) = (self.thumb_grip, self.thumb()) else { return };
        let track = self.size.height - (thumb.height() + 4.0);
        if track > 0.0 {
            self.scroll = ((y - grip) / track * self.max_scroll()).clamp(0.0, self.max_scroll());
        }
    }
}

/// When a file was last written, if it is there.
fn written(path: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|file| file.modified()).ok()
}

/// The pixels of a picture in the form the renderer takes. The same
/// pixels give the same image again, so the renderer keeps what it
/// uploaded.
fn image_data(
    images: &mut HashMap<Embed, (Picture, ImageData)>,
    embed: &Embed,
    picture: &Picture,
) -> ImageData {
    // Formulas come and go as they are typed.
    if images.len() > 512 {
        images.clear();
    }
    if let Some((known, image)) = images.get(embed)
        && Arc::ptr_eq(&known.rgba, &picture.rgba)
    {
        return image.clone();
    }
    let image = ImageData {
        data: Blob::new(Arc::new(PictureBytes(picture.rgba.clone()))),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width: picture.width,
        height: picture.height,
    };
    images.insert(embed.clone(), (picture.clone(), image.clone()));
    image
}

/// The bytes of a picture, shared with the host.
struct PictureBytes(Arc<Vec<u8>>);

impl AsRef<[u8]> for PictureBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// Open an editor on a Markdown text with the caret in its first block.
pub fn open(markdown: &str) -> Editor {
    open_with(markdown, Syntax::standard())
}

/// The same with the inline syntax of the host, which is also the syntax
/// the file is saved in.
/// An editor on a document with nothing in it, not even an empty line:
/// a replica that is about to get its content from another one.
pub fn open_replica(syntax: Syntax) -> Editor {
    Editor::with_syntax(Doc::new(Arc::new(Schema::core())), syntax)
}

pub fn open_with(markdown: &str, syntax: Syntax) -> Editor {
    let mut doc = Doc::new(Arc::new(Schema::core()));
    let mut blocks = syntax.import(markdown);
    if blocks.is_empty() {
        blocks = syntax.import("<br>");
    }
    doc.edit(Origin::System, |edit| edit.insert_trees(Parent::Root, 0, &blocks))
        .expect("an imported file is a valid document");
    let tree = doc.tree();
    let first = tree.iter().find(|node| doc.schema().spec(&node.kind).text != TextKind::None);
    let caret = first.map(|node| Position::new(node.id.clone(), 0, Affinity::After));
    let mut editor = Editor::with_syntax(doc, syntax);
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
            PointerEvent::Scroll(PointerScrollEvent { delta, state, .. })
                if self
                    .menu_panel()
                    .is_some_and(|(panel, _, _)| panel.contains(ctx.local_position(state.position))) =>
            {
                // Over the completion menu the wheel walks its items.
                let down = match delta {
                    ScrollDelta::PixelDelta(PhysicalPosition { y, .. }) => *y < 0.0,
                    ScrollDelta::LineDelta(_, y) | ScrollDelta::PageDelta(_, y) => *y < 0.0,
                };
                self.menu.step(down);
                ctx.request_render();
                ctx.set_handled();
            }
            PointerEvent::Scroll(PointerScrollEvent { delta, .. }) => {
                self.toolbar_pin = None;
                let by = match delta {
                    ScrollDelta::PixelDelta(PhysicalPosition { y, .. }) => -y,
                    ScrollDelta::LineDelta(_, y) => -f64::from(*y) * LINE * 3.0,
                    ScrollDelta::PageDelta(_, y) => -f64::from(*y) * self.size.height,
                };
                self.scroll = (self.scroll + by).clamp(0.0, self.max_scroll());
                self.refresh(ctx);
                ctx.set_handled();
            }
            PointerEvent::Down(PointerButtonEvent { pointer, state, .. })
                if pointer.pointer_type == PointerType::Touch =>
            {
                if self.follow_disk() {
                    self.changed(ctx);
                }
                ctx.request_focus();
                ctx.capture_pointer();
                self.column = None;
                self.preedit = None;
                self.touch_down(ctx, ctx.local_position(state.position), state.time);
            }
            PointerEvent::Move(PointerUpdate { current, .. }) if self.touch.is_some() => {
                self.touch_move(ctx, ctx.local_position(current.position), current.time);
            }
            PointerEvent::Up(_) | PointerEvent::Cancel(_) if self.touch.is_some() => {
                if matches!(event, PointerEvent::Cancel(_))
                    && let Some(touch) = &mut self.touch
                {
                    // The system took the gesture away. It was no tap.
                    touch.doing = Gesture::Selecting;
                }
                self.touch_up(ctx);
            }
            PointerEvent::Down(PointerButtonEvent {
                button: None | Some(PointerButton::Primary),
                state,
                ..
            }) => {
                self.handles = false;
                if let Some(keyboard) = &self.keyboard {
                    keyboard.show(true);
                }
                if self.follow_disk() {
                    self.changed(ctx);
                }
                let point = ctx.local_position(state.position);
                let command =
                    if cfg!(target_os = "macos") { state.modifiers.meta() } else { state.modifiers.ctrl() };
                ctx.request_focus();
                ctx.capture_pointer();
                self.press(ctx, point, state.modifiers.shift(), command, state.count);
            }
            PointerEvent::Move(PointerUpdate { current, .. }) if ctx.is_active() => {
                let point = ctx.local_position(current.position);
                if let Some(drag) = &self.block_drag {
                    // A block on its way: show where it would go.
                    let moved = drag.moved || (point - drag.from).hypot() > 4.0;
                    let target = if moved { self.drop_target(&drag.id, point) } else { None };
                    if let Some(drag) = &mut self.block_drag {
                        drag.moved = moved;
                        drag.target = target;
                    }
                    ctx.request_render();
                } else if self.thumb_grip.is_some() {
                    self.drag_thumb(point.y);
                    self.refresh(ctx);
                } else if let (true, Some((row, shown))) = (self.dragging, self.hit(point)) {
                    // Only a press in the text drags a selection along. One
                    // on a button or a handle leaves it as it is.
                    let before = self.editor.selection();
                    self.select_at(row, shown, true);
                    if self.editor.selection() != before {
                        self.changed(ctx);
                    }
                }
            }
            PointerEvent::Move(PointerUpdate { current, .. }) => {
                // The table and the block under the pointer show their
                // handles.
                let point = ctx.local_position(current.position);
                // The item of the completion menu under the pointer is
                // the one a click picks, so it is the one that is marked.
                if let Some(index) = self.menu_item_at(point)
                    && index != self.menu.highlight()
                {
                    self.menu.highlight_at(index);
                    ctx.request_render();
                }
                let table = self.table_at(point);
                let block = self.block_at(point);
                if table != self.hover_table || block != self.hover_block {
                    self.hover_table = table;
                    self.hover_block = block;
                    ctx.request_render();
                }
            }
            PointerEvent::Leave(_) if self.hover_table.is_some() || self.hover_block.is_some() => {
                self.hover_block = None;
                self.hover_table = None;
                ctx.request_render();
            }
            PointerEvent::Up(_) if self.block_drag.is_some() => {
                let Some(drag) = self.block_drag.take() else { return };
                let done = match drag.target {
                    Some((target, after)) => self.editor.move_block_to(&drag.id, &target, after).map(drop),
                    // A click on the handle selects the text of the block.
                    None if !drag.moved
                        && self.row_of(&drag.id).is_some_and(|row| self.rows[row].text != TextKind::None) =>
                    {
                        self.editor
                            .focus(&Position::new(drag.id.clone(), 0, Affinity::After))
                            .and_then(|()| self.editor.select_block())
                    }
                    None => Ok(()),
                };
                self.report(done);
                self.changed(ctx);
            }
            PointerEvent::Up(_) | PointerEvent::Cancel(_) => {
                self.block_drag = None;
                self.thumb_grip = None;
                if std::mem::take(&mut self.dragging) {
                    // The selection is made, so the toolbar may show.
                    ctx.request_render();
                }
            }
            _ => {}
        }
    }

    fn on_text_event(&mut self, ctx: &mut EventCtx<'_>, _props: &mut PropertiesMut<'_>, event: &TextEvent) {
        // A key acts on the file as it is now.
        let pressed = match event {
            TextEvent::Keyboard(event) => event.state == KeyState::Down,
            TextEvent::Ime(Ime::Commit(_)) | TextEvent::ClipboardPaste(_) => true,
            _ => false,
        };
        if pressed && self.preedit.is_none() && self.follow_disk() {
            self.changed(ctx);
        }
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
                let alt = event.modifiers.alt() && !event.modifiers.ctrl();
                // Android names Enter, Tab and Backspace by the character
                // they stand for.
                let named = match &event.key {
                    Key::Character(text) => match text.as_str() {
                        "\n" | "\r" => Some(NamedKey::Enter),
                        "\t" => Some(NamedKey::Tab),
                        "\u{8}" => Some(NamedKey::Backspace),
                        "\u{7f}" => Some(NamedKey::Delete),
                        _ => None,
                    },
                    Key::Named(_) => None,
                };
                let key = named.map_or_else(|| event.key.clone(), Key::Named);
                self.key(&key, event.modifiers.shift(), command, alt)
            }
            TextEvent::Ime(Ime::Preedit(text, caret)) => {
                let caret = caret.map_or(text.len(), |(_, end)| end.min(text.len()));
                self.preedit = (!text.is_empty()).then(|| (text.clone(), caret));
                true
            }
            TextEvent::Ime(Ime::Commit(text)) => {
                self.preedit = None;
                match &mut self.find {
                    _ if self.link.is_open() => self.link.insert(text),
                    Some(bar) => bar.insert(text, &self.editor),
                    None => {
                        let inserted = self.editor.insert(text);
                        self.report(inserted);
                    }
                }
                true
            }
            TextEvent::Ime(Ime::Disabled) => self.preedit.take().is_some(),
            TextEvent::ClipboardPaste(text) => {
                match &mut self.find {
                    _ if self.link.is_open() => self.link.insert(text.trim()),
                    Some(bar) => bar.insert(text.lines().next().unwrap_or(""), &self.editor),
                    None => {
                        let pasted = self.editor.paste(text);
                        self.report(pasted);
                    }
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

    fn on_anim_frame(&mut self, ctx: &mut UpdateCtx<'_>, _props: &mut PropertiesMut<'_>, interval: u64) {
        let seconds = interval as f64 / 1e9;
        let resting = self.touch.as_mut().filter(|touch| touch.doing == Gesture::Resting).map(|touch| {
            touch.rested += seconds;
            touch.rested
        });
        match resting {
            Some(rested) if rested >= LONG_PRESS => self.long_press(ctx),
            Some(_) => ctx.request_anim_frame(),
            None => {}
        }
        if self.glide != 0.0 && self.touch.is_none() {
            // A frame may come late. It still moves the document only so
            // far.
            let seconds = seconds.min(0.05);
            let to = (self.scroll - self.glide * seconds).clamp(0.0, self.max_scroll());
            // Friction: the speed falls to a third in a second or so.
            self.glide *= (-seconds * 3.0).exp();
            if to == self.scroll || self.glide.abs() < 30.0 {
                self.glide = 0.0;
            } else {
                ctx.request_anim_frame();
            }
            self.scroll = to;
            self.refresh(ctx);
        }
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
        let width = if bc.is_width_bounded() { bc.max().width } else { 720.0 };
        let height = if bc.is_height_bounded() { bc.max().height } else { 600.0 };
        if width != self.size.width {
            // Every measured height was measured at the old width, so the
            // rows are made again.
            self.heights.clear();
            self.shape = u64::MAX;
        }
        // What the keyboard covers is not there to show text in.
        self.size = Size::new(width, (height - self.insets.1).max(LINE));
        let (fcx, lcx) = ctx.text_contexts();
        self.rebuild(fcx, lcx);
        let whole = Size::new(width, height);
        ctx.set_clip_path(whole.to_rect());
        whole
    }

    fn paint(&mut self, ctx: &mut PaintCtx<'_>, _props: &PropertiesRef<'_>, scene: &mut Scene) {
        let fill = |scene: &mut Scene, color: Color, rect: Rect| {
            scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &rect);
        };
        fill(scene, Color::from_rgb8(0xfc, 0xfc, 0xfa), ctx.size().to_rect());
        let brushes = brushes();
        let line = Color::from_rgb8(0xd4, 0xd6, 0xdb);
        let accent = Color::from_rgb8(0x1f, 0x5f, 0xd0);
        let up = Vec2::new(0.0, -self.scroll);
        let (top, bottom) = (self.scroll, self.scroll + self.size.height);
        let on_screen = |row: &&Row| row.y + row.height >= top && row.y <= bottom;

        for bar in &self.bars {
            let (first, last) = (&self.rows[bar.first], &self.rows[bar.last]);
            if last.y + last.height >= top && first.y <= bottom {
                fill(scene, line, Rect::new(bar.x, first.y, bar.x + 3.0, last.y + last.height) + up);
            }
        }
        for grid in &self.grids {
            // A table: a line above each row and between the columns, and
            // a shade behind the head.
            let Some(last) = grid.bands.last() else { continue };
            let top_of =
                |band: &Range<usize>| self.rows.get(band.start).map_or(0.0, |cell| cell.y - CELL_PAD);
            let bottom_of = |band: &Range<usize>| {
                let tallest = self.rows[band.clone()].iter().map(|cell| cell.height).fold(LINE, f64::max);
                top_of(band) + tallest + CELL_PAD * 2.0
            };
            let (table_top, table_bottom) = (top_of(&grid.bands[0]), bottom_of(last));
            if table_bottom < top || table_top > bottom {
                continue;
            }
            let head = Rect::new(grid.x, table_top, grid.x + grid.width, bottom_of(&grid.bands[0]));
            fill(scene, Color::from_rgb8(0xf3, 0xf4, 0xf6), head + up);
            let mut rule = |from: (f64, f64), to: (f64, f64)| {
                let rule = Line::new((from.0, from.1 - self.scroll), (to.0, to.1 - self.scroll));
                scene.stroke(&Stroke::new(1.0), Affine::IDENTITY, line, None, &rule);
            };
            for band in &grid.bands {
                rule((grid.x, top_of(band)), (grid.x + grid.width, top_of(band)));
            }
            rule((grid.x, table_bottom), (grid.x + grid.width, table_bottom));
            for column in 0..=grid.columns {
                let x = grid.x + grid.width * column as f64 / grid.columns as f64;
                rule((x, table_top), (x, table_bottom));
            }
        }
        for row in self.rows.iter().filter(on_screen) {
            // A formula that shows its picture stands on no shade.
            let pictured = row.math && self.laid.get(&row.id).is_some_and(|laid| laid.shown.centered);
            if row.shaded && !pictured {
                let shade = Color::from_rgb8(0xf0, 0xf1, 0xf3);
                fill(scene, shade, row.rect(self.size.width).inflate(8.0, 4.0) + up);
            }
            if row.divider {
                let y = row.y + row.height / 2.0 - self.scroll;
                let rule = Line::new((row.x, y), (self.size.width - PADDING, y));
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
            let place = |index: usize, position: &Position, own: Option<usize>| {
                let row = &self.rows[index];
                // An end that is far off the screen has no layout. The
                // blocks on the screen are then selected as a whole.
                let Some(laid) = self.laid.get(&row.id) else { return 0 };
                if let Some(own) = own {
                    return laid.shown.to_shown(own);
                }
                // An end at the edge of its block takes the markers that
                // stand there along, such as the `<` of a link.
                let length = self.editor.doc().inline(&row.id).map_or(0, |content| content.len());
                match position.offset {
                    0 => 0,
                    offset if offset >= length => laid.shown.text.len(),
                    _ => self.shown_offset(row, laid, position),
                }
            };
            let anchor_at = (anchor, place(anchor, &selection.anchor, own.map(|own| own.anchor)));
            let head_at = (head, place(head, &selection.head, own.map(|own| own.head)));
            let (start, end) = if anchor_at <= head_at { (anchor_at, head_at) } else { (head_at, anchor_at) };
            for (index, row) in self.rows.iter().enumerate().take(end.0 + 1).skip(start.0) {
                let Some(laid) = self.laid.get(&row.id).filter(|_| on_screen(&row)) else { continue };
                let from = if index == start.0 { start.1 } else { 0 };
                let to = if index == end.0 { end.1 } else { usize::MAX };
                let range = masonry::parley::Selection::new(
                    Cursor::from_byte_index(&laid.layout, from, Default::default()),
                    Cursor::from_byte_index(&laid.layout, to, Default::default()),
                );
                for (rect, _) in range.geometry(&laid.layout) {
                    let rect = bounding_box_to_rect(rect) + Vec2::new(row.x, row.y) + up;
                    fill(scene, Color::from_rgb8(0xc7, 0xdc, 0xfb), rect);
                }
            }
        }

        // What the checkers found: a line under each finding.
        for found in self.editor.diagnostics() {
            let Some(row) = self.row_of(&found.block).map(|index| &self.rows[index]) else { continue };
            let Some(laid) = self.laid.get(&row.id).filter(|_| on_screen(&row)) else { continue };
            let place = |offset: u32, affinity: Affinity| {
                let position = Position::new(found.block.clone(), offset, affinity);
                Cursor::from_byte_index(
                    &laid.layout,
                    self.shown_offset(row, laid, &position),
                    Default::default(),
                )
            };
            let range = masonry::parley::Selection::new(
                place(found.range.start, Affinity::After),
                place(found.range.end, Affinity::Before),
            );
            let color = match found.severity {
                Severity::Error => Color::from_rgb8(0xd9, 0x3a, 0x3a),
                Severity::Warning => Color::from_rgb8(0xe0, 0x8a, 0x00),
                Severity::Hint => Color::from_rgb8(0x4a, 0x86, 0xd8),
            };
            for (rect, _) in range.geometry(&laid.layout) {
                let rect = bounding_box_to_rect(rect) + Vec2::new(row.x, row.y) + up;
                fill(scene, color, Rect::new(rect.x0, rect.y1 - 3.0, rect.x1, rect.y1 - 1.5));
            }
        }

        // What the find bar found, the current match in a stronger color.
        if let Some(bar) = &self.find {
            for (number, found) in bar.matches().iter().enumerate() {
                let Some(row) = self.row_of(&found.block).map(|index| &self.rows[index]) else { continue };
                let Some(laid) = self.laid.get(&row.id).filter(|_| on_screen(&row)) else { continue };
                let place = |offset: u32, affinity: Affinity| {
                    let position = Position::new(found.block.clone(), offset, affinity);
                    Cursor::from_byte_index(
                        &laid.layout,
                        self.shown_offset(row, laid, &position),
                        Default::default(),
                    )
                };
                let range = masonry::parley::Selection::new(
                    place(found.range.start, Affinity::After),
                    place(found.range.end, Affinity::Before),
                );
                let color = match bar.current() == Some(number) {
                    true => Color::from_rgb8(0xff, 0xb3, 0x47),
                    false => Color::from_rgb8(0xff, 0xe9, 0x9a),
                };
                for (rect, _) in range.geometry(&laid.layout) {
                    fill(scene, color, bounding_box_to_rect(rect) + Vec2::new(row.x, row.y) + up);
                }
            }
        }

        for row in self.rows.iter().filter(on_screen) {
            if let Marker::Task(checked) = row.marker {
                // Drawn, since not every font has the box characters.
                let frame = (row.task_box() + up).to_rounded_rect(3.0);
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
            let Some(laid) = self.laid.get(&row.id) else { continue };
            let y = row.y - self.scroll;
            if let Some(marker) = &laid.marker {
                let x = row.x - f64::from(marker.width()) - 8.0;
                render_text(scene, Affine::translate((x, y)), marker, &brushes, true);
            }
            render_text(scene, Affine::translate((row.x, y)), &laid.layout, &brushes, true);
            for (rect, image) in &laid.pictures {
                let scale = rect.width() / f64::from(image.width.max(1));
                let place = Affine::translate((row.x + rect.x0, y + rect.y0)) * Affine::scale(scale);
                let brush = masonry::peniko::ImageBrush { image, sampler: Default::default() };
                scene.draw_image(brush, place);
            }
        }
        if focused && let Some(caret) = self.caret_rect() {
            fill(scene, accent, caret);
        }
        // Text that scrolls up goes under the bars of the system.
        if self.insets.0 > 0.0 {
            let bar = Rect::new(0.0, 0.0, ctx.size().width, self.insets.0);
            fill(scene, Color::from_rgb8(0xfc, 0xfc, 0xfa), bar);
        }
        // A selection made by touch has a handle at each end to drag.
        if let Some((anchor, head)) = self.selection_handle_rects() {
            for knob in [anchor, head] {
                let circle = masonry::kurbo::Circle::new(knob.center(), KNOB);
                scene.fill(Fill::NonZero, Affine::IDENTITY, accent, None, &circle);
                let stem =
                    Rect::new(knob.center().x - 1.0, knob.y0 - 2.0, knob.center().x + 1.0, knob.y0 + 2.0);
                fill(scene, accent, stem);
            }
        }
        // The handle of the block under the pointer: six dots. While a
        // block is dragged, a line shows where it would go.
        let held = self.block_drag.as_ref().map(|drag| &drag.id).or(self.hover_block.as_ref());
        if let Some(spot) = held.and_then(|id| self.spots().into_iter().find(|spot| &spot.id == id)) {
            let rect = self.handle_rect(&spot);
            let color = if self.block_drag.is_some() {
                Color::from_rgb8(0x3b, 0x82, 0xf6)
            } else {
                Color::from_rgb8(0xb4, 0xba, 0xc4)
            };
            for dot in 0..6 {
                let center =
                    (rect.x0 + 2.5 + 5.0 * f64::from(dot % 2), rect.y0 + 4.0 + 5.0 * f64::from(dot / 2));
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    color,
                    None,
                    &masonry::kurbo::Circle::new(center, 1.5),
                );
            }
        }
        if let Some(drop) = self.drop_line() {
            let blue = Color::from_rgb8(0x3b, 0x82, 0xf6);
            scene.stroke(&Stroke::new(2.0), Affine::IDENTITY, blue, None, &drop);
        }
        if let Some((panel, buttons)) = self.toolbar() {
            // The selection toolbar. A button whose mark the selection
            // has is shaded.
            scene.fill(Fill::NonZero, Affine::IDENTITY, Color::WHITE, None, &panel.to_rounded_rect(6.0));
            scene.stroke(&Stroke::new(1.0), Affine::IDENTITY, line, None, &panel.to_rounded_rect(6.0));
            let (fcx, lcx) = ctx.text_contexts();
            for (item, active, rect) in buttons {
                if active {
                    let color = Color::from_rgb8(0xe3, 0xed, 0xfd);
                    scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &rect.to_rounded_rect(4.0));
                }
                let label = item.label();
                let style = match item {
                    ToolbarItem::Bold => vec![(0..label.len(), Style::Bold)],
                    ToolbarItem::Italic => vec![(0..label.len(), Style::Italic)],
                    ToolbarItem::Strike => vec![(0..label.len(), Style::Strike)],
                    ToolbarItem::Code => vec![(0..label.len(), Style::Mono)],
                    ToolbarItem::Link => vec![(0..label.len(), Style::Link)],
                };
                let layout = Self::text_layout(fcx, lcx, label, 14.0, &style, 80.0);
                let x = rect.x0 + (rect.width() - f64::from(layout.width())) / 2.0;
                render_text(scene, Affine::translate((x, rect.y0 + 1.0)), &layout, &brushes, true);
            }
        }
        if self.link.is_open() {
            // The link popover: the address, and what the keys do.
            let hint = if self.link.is_existing() {
                "Enter applies · Delete removes the link · Esc cancels"
            } else {
                "Enter applies · Esc cancels"
            };
            if let Some(panel) = self.link_panel() {
                let width = panel.width();
                scene.fill(Fill::NonZero, Affine::IDENTITY, Color::WHITE, None, &panel.to_rounded_rect(6.0));
                scene.stroke(&Stroke::new(1.0), Affine::IDENTITY, line, None, &panel.to_rounded_rect(6.0));
                let (fcx, lcx) = ctx.text_contexts();
                // A long address shows its end, where the typing is.
                let count = self.link.href.chars().count();
                let tail: String = self.link.href.chars().skip(count.saturating_sub(44)).collect();
                let address = format!("Link: {}{tail}|", if count > 44 { "…" } else { "" });
                let lines =
                    [(address, 14.0, Vec::new()), (hint.to_owned(), 12.0, vec![(0..hint.len(), Style::Dim)])];
                for (index, (text, size, styles)) in lines.iter().enumerate() {
                    let layout = Self::text_layout(fcx, lcx, text, *size, styles, width - 20.0);
                    let at = (panel.x0 + 10.0, panel.y0 + 6.0 + LINE * index as f64);
                    render_text(scene, Affine::translate(at), &layout, &brushes, true);
                }
            }
        }
        // The handles of a table, and the one whose menu is open in blue.
        for (handle, rect) in self.handles() {
            let color = if self.menu_handle.as_ref() == Some(&handle) {
                Color::from_rgb8(0x3b, 0x82, 0xf6)
            } else {
                Color::from_rgb8(0xc9, 0xce, 0xd6)
            };
            scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &rect.to_rounded_rect(4.0));
        }
        if let Some((panel, row)) = self.table_menu_panel() {
            scene.fill(Fill::NonZero, Affine::IDENTITY, Color::WHITE, None, &panel.to_rounded_rect(6.0));
            scene.stroke(&Stroke::new(1.0), Affine::IDENTITY, line, None, &panel.to_rounded_rect(6.0));
            let (fcx, lcx) = ctx.text_contexts();
            for (index, item) in self.table_menu.items().iter().enumerate() {
                let top = panel.y0 + 4.0 + row * index as f64;
                if index == self.table_menu.highlight() {
                    let band = Rect::new(panel.x0 + 4.0, top, panel.x1 - 4.0, top + row);
                    let color = Color::from_rgb8(0xe3, 0xed, 0xfd);
                    scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &band.to_rounded_rect(4.0));
                }
                let layout = Self::text_layout(fcx, lcx, item.label(), 14.0, &[], panel.width() - 24.0);
                render_text(scene, Affine::translate((panel.x0 + 12.0, top + 3.0)), &layout, &brushes, true);
            }
        }
        if let Some((panel, row, first)) = self.menu_panel() {
            // The completion menu: a window of eight items around the
            // highlighted one.
            let items = self.menu.items();
            let shown = &items[first..items.len().min(first + 8)];
            let (x, y, width) = (panel.x0, panel.y0, panel.width());
            scene.fill(Fill::NonZero, Affine::IDENTITY, Color::WHITE, None, &panel.to_rounded_rect(6.0));
            scene.stroke(&Stroke::new(1.0), Affine::IDENTITY, line, None, &panel.to_rounded_rect(6.0));
            let (fcx, lcx) = ctx.text_contexts();
            for (index, item) in shown.iter().enumerate() {
                let top = y + 4.0 + row * index as f64;
                if first + index == self.menu.highlight() {
                    let band = Rect::new(x + 4.0, top, x + width - 4.0, top + row);
                    let color = Color::from_rgb8(0xe3, 0xed, 0xfd);
                    scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &band.to_rounded_rect(4.0));
                }
                let layout = Self::text_layout(fcx, lcx, &item.label, 14.0, &[], width - 24.0);
                render_text(scene, Affine::translate((x + 12.0, top + 3.0)), &layout, &brushes, true);
            }
        }
        let menu_open = self.menu.is_open() && !self.menu.items().is_empty();
        if let (false, Some(found), Some(caret)) =
            (menu_open, self.editor.diagnostic_at_caret(), self.caret_rect())
        {
            // What the finding at the caret says, and how to take its fix.
            let fix = found.fixes.first().map(|fix| format!("   Ctrl+. → {fix}")).unwrap_or_default();
            let text = format!("{}{fix}", found.message);
            let (fcx, lcx) = ctx.text_contexts();
            let layout = Self::text_layout(fcx, lcx, &text, 13.0, &[], 360.0);
            let (width, height) = (f64::from(layout.width()) + 20.0, f64::from(layout.height()) + 10.0);
            let x = caret.x0.min(self.size.width - width - 12.0).max(8.0);
            let y = if caret.y1 + height + 6.0 > self.size.height {
                caret.y0 - height - 6.0
            } else {
                caret.y1 + 6.0
            };
            let panel = Rect::new(x, y, x + width, y + height);
            scene.fill(Fill::NonZero, Affine::IDENTITY, Color::WHITE, None, &panel.to_rounded_rect(6.0));
            scene.stroke(&Stroke::new(1.0), Affine::IDENTITY, line, None, &panel.to_rounded_rect(6.0));
            render_text(scene, Affine::translate((x + 10.0, y + 5.0)), &layout, &brushes, true);
        }
        if let Some(bar) = &self.find {
            // The bar itself: two lines in a box at the top right.
            let count = match bar.current() {
                Some(current) => format!("{} of {}", current + 1, bar.matches().len()),
                None => "no match".to_owned(),
            };
            let on = |on: bool, label: &str| if on { label.to_uppercase() } else { label.to_owned() };
            let options = format!(
                "{} {} {} {}",
                on(bar.options.case_sensitive, "alt+c case"),
                on(bar.options.whole_word, "alt+w word"),
                on(bar.options.regex, "alt+r regex"),
                on(bar.options.preserve_case, "alt+p keep case"),
            );
            let caret = |here: bool| if here { "▏" } else { "" };
            let lines = [
                format!("Find: {}{}   {count}", bar.query, caret(!bar.in_replacement)),
                format!("Replace: {}{}", bar.replacement, caret(bar.in_replacement)),
                options,
            ];
            let (width, height) = (420.0_f64.min(self.size.width - 24.0), LINE * 3.0 + 12.0);
            let panel = Rect::new(self.size.width - width - 16.0, 8.0, self.size.width - 16.0, 8.0 + height);
            scene.fill(Fill::NonZero, Affine::IDENTITY, Color::WHITE, None, &panel.to_rounded_rect(6.0));
            scene.stroke(&Stroke::new(1.0), Affine::IDENTITY, line, None, &panel.to_rounded_rect(6.0));
            let (fcx, lcx) = ctx.text_contexts();
            for (index, text) in lines.iter().enumerate() {
                let dim: Vec<(Range<usize>, Style)> =
                    if index == 2 { vec![(0..text.len(), Style::Dim)] } else { Vec::new() };
                let size = if index == 2 { 12.0 } else { 14.0 };
                let layout = Self::text_layout(fcx, lcx, text, size, &dim, width - 20.0);
                let at = (panel.x0 + 10.0, panel.y0 + 6.0 + LINE * index as f64);
                render_text(scene, Affine::translate(at), &layout, &brushes, true);
            }
        }
        if let Some(thumb) = self.thumb() {
            let alpha = if self.thumb_grip.is_some() { 0xb0 } else { 0x70 };
            let color = Color::from_rgba8(0x60, 0x64, 0x6c, alpha);
            scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &thumb.to_rounded_rect(3.0));
        }
    }

    fn accessibility_role(&self) -> Role {
        Role::Document
    }

    /// Every block on the screen is a node with its text runs below it, so
    /// a screen reader can read by block and by line and follow the caret.
    /// The blocks are a flat list for now, nesting is not told.
    fn accessibility(&mut self, ctx: &mut AccessCtx<'_>, _props: &PropertiesRef<'_>, node: &mut AccessNode) {
        let mut access = std::mem::take(&mut self.access);
        access.retain(|id, _| self.laid.contains_key(id));
        let up = Vec2::new(0.0, -self.scroll);
        for row in &self.rows {
            let Some(laid) = self.laid.get(&row.id) else { continue };
            let (id, runs) = access
                .entry(row.id.clone())
                .or_insert_with(|| (NodeId::from(WidgetId::next()), LayoutAccessibility::default()));
            let mut block = AccessNode::new(match (row.level, row.marker, row.shaded) {
                (Some(_), ..) => Role::Heading,
                (None, Marker::None, true) => Role::Code,
                (None, Marker::None, false) => Role::Paragraph,
                (None, ..) => Role::ListItem,
            });
            if let Some(level) = row.level {
                block.set_level(level);
            }
            if let Marker::Task(checked) = row.marker {
                block.set_toggled(if checked { Toggled::True } else { Toggled::False });
            }
            let bounds = row.rect(self.size.width) + up;
            block.set_bounds(masonry::accesskit::Rect {
                x0: bounds.x0,
                y0: bounds.y0,
                x1: bounds.x1,
                y1: bounds.y1,
            });
            // The text the layout was made from, which is never empty.
            let text = if laid.shown.text.is_empty() { " " } else { laid.shown.text.as_str() };
            let next = || NodeId::from(WidgetId::next());
            let y = row.y - self.scroll;
            runs.build_nodes(text, &laid.layout, ctx.tree_update(), &mut block, next, row.x, y);
            ctx.tree_update().nodes.push((*id, block));
            node.push_child(*id);
        }
        self.access = access;

        // The selection, as places in the text runs.
        let place = |position: &Position, own: Option<usize>| {
            let row = &self.rows[self.row_of(&position.block)?];
            let (laid, (_, runs)) = (self.laid.get(&row.id)?, self.access.get(&row.id)?);
            let shown =
                own.map_or_else(|| self.shown_offset(row, laid, position), |own| laid.shown.to_shown(own));
            Cursor::from_byte_index(&laid.layout, shown, Default::default())
                .to_access_position(&laid.layout, runs)
        };
        if let (Some(selection), Some(buffer)) = (self.editor.selection(), self.editor.buffer()) {
            let own = buffer.selection();
            let same_block = selection.anchor.block == selection.head.block;
            let focus = place(&selection.head, Some(own.head));
            // An anchor that is off the screen has no text run to point at.
            let anchor = place(&selection.anchor, same_block.then_some(own.anchor)).or(focus);
            if let (Some(anchor), Some(focus)) = (anchor, focus) {
                node.set_text_selection(TextSelection { anchor, focus });
            }
        }
    }

    fn children_ids(&self) -> ChildrenIds {
        ChildrenIds::new()
    }
}
