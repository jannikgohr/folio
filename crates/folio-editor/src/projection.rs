//! The whole document as one text, for a view that edits it as text, as
//! the web view does with CodeMirror.
//!
//! Every block is one line of the text, or several for code, and the lines
//! are joined by line breaks. The block with the caret shows its buffer,
//! every other block the Markdown its buffer would start with. Bullets,
//! numbers, task boxes and quote bars are not in the text. The view draws
//! them from each line's [`LineInfo`].
//!
//! The view tells the projection what the user did to its text. The
//! projection hands it to the editor and answers with what the view has to
//! change so that its text equals the projection again. For plain typing
//! that is nothing.

use std::collections::HashMap;
use std::ops::Range;

use folio_markdown::{ParsedInline, attr};
use folio_model::{AttrValue, BlockId, Inline, Node, Position, Schema, TextKind, kind};

use crate::buffer::{BufferSelection, EditorError, read, write};
use crate::editor::{Editor, Selection};
use crate::input::InputState;

type Result<T> = std::result::Result<T, EditorError>;

/// What a view draws around the text of a block.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineInfo {
    pub kind: String,
    /// How many list items hold the block.
    pub depth: u32,
    /// How many quotes hold the block.
    pub quotes: u32,
    /// The level of a heading.
    pub level: Option<u8>,
    /// The number of an item in an ordered list. `None` for a bullet.
    pub number: Option<i64>,
    /// Whether a task is done. `None` for anything but a task.
    pub checked: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub block: BlockId,
    pub text: String,
    pub info: LineInfo,
    /// What a line without the caret was written from, so it is written
    /// again only when that changes.
    source: Option<Inline>,
}

/// Replace `from..to` of the view's text with `insert`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub from: usize,
    pub to: usize,
    pub insert: String,
}

/// What a view does after a call: apply the changes, in order, then put
/// the selection at `anchor..head`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub changes: Vec<Change>,
    pub anchor: usize,
    pub head: usize,
}

pub struct Projection {
    lines: Vec<Line>,
    index: HashMap<BlockId, usize>,
    /// The block whose line shows its buffer.
    active: Option<BlockId>,
    /// The shape counter of the document when the lines were laid out.
    shape: u64,
}

impl Projection {
    pub fn new(editor: &Editor) -> Self {
        let mut projection = Projection { lines: Vec::new(), index: HashMap::new(), active: None, shape: 0 };
        projection.shape = editor.doc().take_changes().shape;
        projection.rebuild(editor);
        projection
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// The text the view shows.
    pub fn text(&self) -> String {
        let mut text = String::with_capacity(self.lines.iter().map(|line| line.text.len() + 1).sum());
        for (index, line) in self.lines.iter().enumerate() {
            if index > 0 {
                text.push('\n');
            }
            text.push_str(&line.text);
        }
        text
    }

    /// Where each line starts in the text.
    pub fn starts(&self) -> Vec<usize> {
        let mut at = 0;
        self.lines
            .iter()
            .map(|line| {
                let start = at;
                at += line.text.len() + 1;
                start
            })
            .collect()
    }

    /// The parse of a line, for a view that styles it.
    pub fn parsed(&self, editor: &Editor, index: usize) -> ParsedInline {
        let line = &self.lines[index];
        if let Some(buffer) = editor.buffer().filter(|buffer| buffer.block() == &line.block) {
            return buffer.parsed().clone();
        }
        let text = text_kind(editor.doc().schema(), &line.info.kind);
        read(
            &line.text,
            text != TextKind::Rich,
            line.info.level.is_some() && text == TextKind::Rich,
            editor.syntax(),
        )
        .1
    }

    /// The view replaced `from..to` of its text with `insert` and put its
    /// selection at `anchor..head`, in its text after the change.
    pub fn input(
        &mut self,
        editor: &mut Editor,
        from: usize,
        to: usize,
        insert: &str,
        anchor: usize,
        head: usize,
    ) -> Result<Update> {
        let mut shown = self.text();
        let starts = self.starts();
        if from > to || to > shown.len() || !shown.is_char_boundary(from) || !shown.is_char_boundary(to) {
            return Err(EditorError::InvalidRange(from..to));
        }
        let (first, start) = locate(&starts, from);
        let (last, end) = locate(&starts, to);
        shown.replace_range(from..to, insert);
        if first == last {
            let block = self.lines[first].block.clone();
            if editor.buffer().map(|buffer| buffer.block()) != Some(&block) {
                let caret = self.position(editor, first, start);
                editor.select(&Selection::caret(caret))?;
            }
            let buffer = editor.buffer().ok_or(EditorError::NoFocus)?;
            let mut text = buffer.text().to_owned();
            if end > text.len() || !text.is_char_boundary(start) || !text.is_char_boundary(end) {
                return Err(EditorError::InvalidRange(from..to));
            }
            text.replace_range(start..end, insert);
            let block_start = starts[first];
            let inside = |offset: usize| {
                let local = offset.checked_sub(block_start).filter(|local| *local <= text.len());
                local.filter(|local| text.is_char_boundary(*local)).unwrap_or(start + insert.len())
            };
            let selection = BufferSelection { anchor: inside(anchor), head: inside(head) };
            editor.apply_input(&InputState { text, selection, composing: None })?;
        } else {
            let selection = Selection {
                anchor: self.position(editor, first, start),
                head: self.position(editor, last, end),
            };
            editor.select(&selection)?;
            if insert.is_empty() {
                editor.delete_selection()?;
            } else if insert.contains('\n') {
                editor.paste(insert)?;
            } else {
                editor.insert(insert)?;
            }
        }
        Ok(self.catch_up(editor, &shown))
    }

    /// The view moved its selection to `anchor..head`.
    pub fn select(&mut self, editor: &mut Editor, anchor: usize, head: usize) -> Result<Update> {
        let shown = self.text();
        let starts = self.starts();
        if anchor > shown.len() || head > shown.len() {
            return Err(EditorError::InvalidRange(anchor..head));
        }
        let (anchor_line, anchor_local) = locate(&starts, anchor);
        let (head_line, head_local) = locate(&starts, head);
        let selection = Selection {
            anchor: self.position(editor, anchor_line, anchor_local),
            head: self.position(editor, head_line, head_local),
        };
        editor.select(&selection)?;
        Ok(self.catch_up(editor, &shown))
    }

    /// Something other than the view changed the editor: a command, undo
    /// or an update from another replica.
    pub fn refresh(&mut self, editor: &Editor) -> Update {
        let shown = self.text();
        self.catch_up(editor, &shown)
    }

    /// Bring the lines up to date and say how the view gets from `shown`
    /// to them.
    fn catch_up(&mut self, editor: &Editor, shown: &str) -> Update {
        let changes = editor.doc().take_changes();
        let active = editor.buffer().map(|buffer| buffer.block().clone());
        if changes.shape != self.shape {
            self.shape = changes.shape;
            self.active = active;
            self.rebuild(editor);
        } else {
            let mut touched = changes.texts;
            touched.extend(self.active.take());
            touched.extend(active.clone());
            self.active = active;
            for block in touched {
                if let Some(&index) = self.index.get(&block) {
                    self.rewrite(editor, index);
                }
            }
        }
        let text = self.text();
        let (anchor, head) = self.selection(editor);
        Update { changes: diff(shown, &text).into_iter().collect(), anchor, head }
    }

    /// Lay the lines out again from the tree, keeping the text of every
    /// line whose block did not change.
    fn rebuild(&mut self, editor: &Editor) {
        let tree = editor.doc().tree();
        let mut found = Vec::new();
        walk(&tree.blocks, 0, 0, editor.doc().schema(), &mut found);
        let mut old: HashMap<BlockId, Line> =
            self.lines.drain(..).map(|line| (line.block.clone(), line)).collect();
        let mut stale = Vec::new();
        self.lines = found
            .into_iter()
            .enumerate()
            .map(|(index, (node, info))| match old.remove(&node.id) {
                // The line of the block with the caret has no source and is
                // always written again.
                Some(line) if line.source.as_ref() == Some(&node.text) && line.info == info => line,
                _ => {
                    stale.push(index);
                    Line { block: node.id.clone(), text: String::new(), info, source: None }
                }
            })
            .collect();
        self.index = self.lines.iter().enumerate().map(|(index, line)| (line.block.clone(), index)).collect();
        for index in stale {
            self.rewrite(editor, index);
        }
    }

    /// Write one line again from the editor.
    fn rewrite(&mut self, editor: &Editor, index: usize) {
        let line = &mut self.lines[index];
        if let Some(buffer) = editor.buffer().filter(|buffer| buffer.block() == &line.block) {
            line.text = buffer.text().to_owned();
            line.source = None;
            return;
        }
        let content = editor.doc().inline(&line.block).unwrap_or_default();
        let text = text_kind(editor.doc().schema(), &line.info.kind);
        line.text = match text {
            TextKind::None => String::new(),
            TextKind::Plain => content.plain_text(),
            TextKind::Rich => write(&content, false, line.info.level, editor.syntax()),
        };
        line.source = Some(content);
    }

    /// The document position of a place in a line.
    fn position(&self, editor: &Editor, index: usize, local: usize) -> Position {
        let line = &self.lines[index];
        if let Some(buffer) = editor.buffer().filter(|buffer| buffer.block() == &line.block) {
            return buffer.position(local);
        }
        let (content, affinity) = self.parsed(editor, index).map.to_content(local);
        Position::new(line.block.clone(), content, affinity)
    }

    /// The editor's selection as places in the text.
    fn selection(&self, editor: &Editor) -> (usize, usize) {
        let (Some(selection), Some(buffer)) = (editor.selection(), editor.buffer()) else { return (0, 0) };
        let starts = self.starts();
        let Some(&head_line) = self.index.get(buffer.block()) else { return (0, 0) };
        let own = buffer.selection();
        let head = starts[head_line] + own.head;
        let anchor = if selection.anchor.block == selection.head.block {
            starts[head_line] + own.anchor
        } else {
            self.index.get(&selection.anchor.block).map_or(head, |&index| {
                let local = self
                    .parsed(editor, index)
                    .map
                    .to_buffer(selection.anchor.offset, selection.anchor.affinity);
                starts[index] + local
            })
        };
        (anchor, head)
    }
}

fn text_kind(schema: &Schema, kind: &str) -> TextKind {
    schema.spec(kind).text
}

/// The line a place in the text is on, and the place within it.
fn locate(starts: &[usize], offset: usize) -> (usize, usize) {
    let index = starts.partition_point(|start| *start <= offset).saturating_sub(1);
    (index, offset - starts.get(index).copied().unwrap_or(0))
}

/// The blocks that get a line, in document order, with what holds them.
fn walk<'a>(
    nodes: &'a [Node],
    depth: u32,
    quotes: u32,
    schema: &Schema,
    out: &mut Vec<(&'a Node, LineInfo)>,
) {
    let mut number: Option<i64> = None;
    for node in nodes {
        let is_item = node.kind == kind::LIST_ITEM;
        let ordered = is_item && node.attrs.get(attr::ORDERED) == Some(&AttrValue::Bool(true));
        number = match (ordered, number, node.attrs.get(attr::START)) {
            (false, ..) => None,
            (true, Some(previous), _) => Some(previous + 1),
            (true, None, Some(AttrValue::Int(start))) => Some(*start),
            (true, None, _) => Some(1),
        };
        let level = (node.kind == kind::HEADING).then(|| match node.attrs.get(attr::LEVEL) {
            Some(AttrValue::Int(level)) => (*level).clamp(1, 6) as u8,
            _ => 1,
        });
        let checked = match node.attrs.get(attr::CHECKED) {
            Some(AttrValue::Bool(checked)) if is_item => Some(*checked),
            _ => None,
        };
        if text_kind(schema, &node.kind) != TextKind::None || node.children.is_empty() {
            let info = LineInfo { kind: node.kind.clone(), depth, quotes, level, number, checked };
            out.push((node, info));
        }
        let (depth, quotes) = match node.kind.as_str() {
            kind::LIST_ITEM => (depth + 1, quotes),
            kind::QUOTE => (depth, quotes + 1),
            _ => (depth, quotes),
        };
        walk(&node.children, depth, quotes, schema, out);
    }
}

/// The one stretch in which two texts differ, as a change from `old` to
/// `new`.
fn diff(old: &str, new: &str) -> Option<Change> {
    if old == new {
        return None;
    }
    let mut prefix = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(prefix) || !new.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let room = old.len().min(new.len()) - prefix;
    let mut suffix = old.bytes().rev().zip(new.bytes().rev()).take(room).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix) {
        suffix -= 1;
    }
    let Range { start, end } = prefix..new.len() - suffix;
    Some(Change { from: prefix, to: old.len() - suffix, insert: new[start..end].to_owned() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::load;

    /// A view that holds a text and applies what the projection answers,
    /// checking after every step that it holds the projection's text.
    struct View {
        text: String,
        selection: (usize, usize),
    }

    impl View {
        fn open(projection: &Projection) -> Self {
            View { text: projection.text(), selection: (0, 0) }
        }

        fn apply(&mut self, update: Update, projection: &Projection) {
            for change in update.changes {
                self.text.replace_range(change.from..change.to, &change.insert);
            }
            self.selection = (update.anchor, update.head);
            assert_eq!(self.text, projection.text(), "the view holds the projection");
        }

        /// Type over the selection, the way a text field does.
        fn typed(&mut self, editor: &mut Editor, projection: &mut Projection, insert: &str) {
            let (from, to) = (self.selection.0.min(self.selection.1), self.selection.0.max(self.selection.1));
            self.text.replace_range(from..to, insert);
            let caret = from + insert.len();
            let update = projection.input(editor, from, to, insert, caret, caret).unwrap();
            self.apply(update, projection);
        }

        fn select(&mut self, editor: &mut Editor, projection: &mut Projection, anchor: usize, head: usize) {
            let update = projection.select(editor, anchor, head).unwrap();
            self.apply(update, projection);
        }
    }

    fn open(scenario: &str) -> (Editor, Projection, View) {
        let editor = load(scenario);
        let mut projection = Projection::new(&editor);
        let mut view = View::open(&projection);
        let update = projection.refresh(&editor);
        view.apply(update, &projection);
        (editor, projection, view)
    }

    #[test]
    fn every_block_is_a_line_and_structure_is_info() {
        let (_, projection, view) = open("# Title|\n\n- a **b**\n  - c\n\n1. one\n2. two\n\n> - [x] done");
        assert_eq!(view.text, "# Title\na **b**\nc\none\ntwo\ndone");
        let infos: Vec<_> = projection.lines().iter().map(|line| &line.info).collect();
        assert_eq!(infos[0].level, Some(1));
        assert_eq!((infos[1].depth, infos[2].depth), (0, 1));
        assert_eq!((infos[3].number, infos[4].number), (Some(1), Some(2)));
        assert_eq!((infos[5].quotes, infos[5].checked), (1, Some(true)));
    }

    #[test]
    fn typing_needs_no_answer_and_rules_answer() {
        let (mut editor, mut projection, mut view) = open("a|\n\nb");
        view.typed(&mut editor, &mut projection, "x");
        assert_eq!((view.text.as_str(), view.selection), ("ax\nb", (2, 2)));

        // A bracket brings its partner, which the view did not type.
        view.typed(&mut editor, &mut projection, "(");
        assert_eq!((view.text.as_str(), view.selection), ("ax()\nb", (3, 3)));

        // `# ` at the start turns the line into a heading that keeps its prefix.
        view.select(&mut editor, &mut projection, 5, 5);
        view.typed(&mut editor, &mut projection, "#");
        view.typed(&mut editor, &mut projection, " ");
        assert_eq!(view.text, "ax()\n# b");
        assert_eq!(projection.lines()[1].info.level, Some(1));
    }

    #[test]
    fn leaving_a_block_writes_it_in_the_canonical_spelling() {
        let (mut editor, mut projection, mut view) = open("a|\n\nb");
        view.typed(&mut editor, &mut projection, " __c__");
        assert_eq!(view.text, "a __c__\nb");
        view.select(&mut editor, &mut projection, view.text.len(), view.text.len());
        assert_eq!(view.text, "a **c**\nb");
    }

    #[test]
    fn a_line_break_splits_and_deleting_it_joins() {
        let (mut editor, mut projection, mut view) = open("ab|");
        view.select(&mut editor, &mut projection, 1, 1);
        view.typed(&mut editor, &mut projection, "\n");
        assert_eq!((view.text.as_str(), view.selection), ("a\nb", (2, 2)));
        view.select(&mut editor, &mut projection, 1, 2);
        view.typed(&mut editor, &mut projection, "");
        assert_eq!((view.text.as_str(), view.selection), ("ab", (1, 1)));
    }

    #[test]
    fn markers_come_and_go_with_the_selection_through_the_parse() {
        let (mut editor, mut projection, mut view) = open("|a **b** c");
        view.select(&mut editor, &mut projection, 5, 5);
        let parsed = projection.parsed(&editor, 0);
        assert!(parsed.constructs.iter().any(|construct| construct.range == (2..7)));
    }

    #[test]
    fn a_command_answers_through_refresh() {
        let (mut editor, mut projection, mut view) = open("- a|");
        editor.enter().unwrap();
        let update = projection.refresh(&editor);
        view.apply(update, &projection);
        assert_eq!((view.text.as_str(), view.selection), ("a\n", (2, 2)));
        assert_eq!(projection.lines()[1].info.kind, kind::LIST_ITEM);
        assert!(editor.undo());
        let update = projection.refresh(&editor);
        view.apply(update, &projection);
        assert_eq!(view.text, "a");
    }

    #[derive(Clone, Debug)]
    enum Step {
        Type(String),
        Select(usize, usize),
        Enter,
        Undo,
    }

    fn arb_step() -> impl proptest::strategy::Strategy<Value = Step> {
        use proptest::prelude::*;
        prop_oneof![
            4 => proptest::sample::select(vec!["a", "é", " ", "*", "**", "_", "[", "]", "(", "#", "- ", "\n", "`", ""])
                .prop_map(|text| Step::Type(text.to_owned())),
            2 => (0usize..200, 0usize..200).prop_map(|(anchor, head)| Step::Select(anchor, head)),
            1 => Just(Step::Enter),
            1 => Just(Step::Undo),
        ]
    }

    /// The nearest place on a character at or before `at`.
    fn place(text: &str, at: usize) -> usize {
        let mut at = at % (text.len() + 1);
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(200))]

        /// Whatever the view does, it holds the projection's text after
        /// every answer, and every line reads back as its block.
        #[test]
        fn the_view_always_holds_the_projection(steps in proptest::collection::vec(arb_step(), 1..40)) {
            let (mut editor, mut projection, mut view) = open("a **b**|\n\n- c\n  - d\n\n# e");
            for step in steps {
                match step {
                    Step::Type(text) => view.typed(&mut editor, &mut projection, &text),
                    Step::Select(anchor, head) => {
                        let (anchor, head) = (place(&view.text, anchor), place(&view.text, head));
                        view.select(&mut editor, &mut projection, anchor, head);
                    }
                    Step::Enter => {
                        editor.enter().unwrap();
                        let update = projection.refresh(&editor);
                        view.apply(update, &projection);
                    }
                    Step::Undo => {
                        editor.undo();
                        let update = projection.refresh(&editor);
                        view.apply(update, &projection);
                    }
                }
                proptest::prop_assert!(editor.doc().tree().is_valid(editor.doc().schema()));
                for (index, line) in projection.lines().iter().enumerate() {
                    let stored = editor.doc().inline(&line.block).unwrap_or_default();
                    if text_kind(editor.doc().schema(), &line.info.kind) == TextKind::Rich {
                        proptest::prop_assert_eq!(projection.parsed(&editor, index).content, stored);
                    }
                }
            }
        }
    }

    #[test]
    fn the_diff_keeps_characters_whole() {
        assert_eq!(diff("aé", "aè"), Some(Change { from: 1, to: 3, insert: "è".to_owned() }));
        assert_eq!(diff("abc", "abc"), None);
        assert_eq!(diff("aaa", "aa"), Some(Change { from: 2, to: 3, insert: String::new() }));
    }
}
