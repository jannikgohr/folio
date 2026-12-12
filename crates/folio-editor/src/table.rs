//! Editing inside tables: moving between cells, and adding and removing
//! rows and columns.
//!
//! A table is a block with rows as children, and a row has cells. The
//! first row is the head. Cells hold text like a paragraph does, on one
//! line.

use folio_markdown::attr;
use folio_model::{AttrValue, Block, BlockId, NewBlock, Origin, Parent, kind};

use crate::buffer::EditorError;
use crate::commands::{Outline, Row};
use crate::editor::Editor;

type Result<T> = std::result::Result<T, EditorError>;

/// Where a cell is in its table.
pub(crate) struct Place {
    pub table: Row,
    /// The rows of the table, top to bottom.
    pub rows: Vec<Row>,
    pub row: usize,
    pub column: usize,
}

impl Place {
    /// The cell at a row and a column, if the row is that long.
    fn cell(&self, row: usize, column: usize) -> Option<&BlockId> {
        self.rows.get(row)?.children.get(column)
    }

    fn columns(&self) -> usize {
        self.rows.iter().map(|row| row.children.len()).max().unwrap_or(0)
    }
}

/// A table with a head and one row, all cells empty.
pub(crate) fn empty_table(columns: usize) -> Block {
    Block::new(kind::TABLE).children(vec![empty_row(columns), empty_row(columns)])
}

/// An empty row of a table with `columns` cells.
fn empty_row(columns: usize) -> Block {
    Block::new(kind::TABLE_ROW).children(vec![Block::new(kind::TABLE_CELL); columns])
}

/// The alignment of a table with a column added or taken away.
fn realign(table: &Row, change: impl FnOnce(&mut Vec<char>)) -> Option<AttrValue> {
    let AttrValue::Str(align) = table.attrs.get(attr::ALIGN)? else { return None };
    let mut letters: Vec<char> = align.chars().collect();
    change(&mut letters);
    Some(AttrValue::Str(letters.into_iter().collect()))
}

impl Editor {
    /// Where the cell with the caret is in its table, or `None` when the
    /// caret is not in a table.
    pub(crate) fn table_place(&self, outline: &Outline) -> Option<Place> {
        let (id, _) = self.caret().ok()?;
        let cell = outline.row(&id).ok().filter(|cell| cell.is(kind::TABLE_CELL))?;
        let own_row = outline.row(cell.parent.as_ref()?).ok()?;
        let table = outline.row(own_row.parent.as_ref()?).ok()?;
        let rows: Vec<Row> = table.children.iter().filter_map(|id| outline.row(id).ok().cloned()).collect();
        let row = rows.iter().position(|row| row.id == own_row.id)?;
        Some(Place { table: table.clone(), rows, row, column: cell.index as usize })
    }

    /// Whether the caret is in a table cell.
    pub fn in_table(&self) -> bool {
        self.table_place(&Outline::of(&self.doc)).is_some()
    }

    fn go_to_cell(&mut self, cell: &BlockId) -> Result<()> {
        self.place_caret(cell, u32::MAX)
    }

    /// Go to the next or the previous cell. Behind the last cell this adds
    /// a row, which is how a table grows while it is filled in.
    pub(crate) fn table_step(&mut self, place: &Place, forward: bool) -> Result<()> {
        let cells: Vec<&BlockId> = place.rows.iter().flat_map(|row| &row.children).collect();
        let own = place.cell(place.row, place.column);
        let at = cells.iter().position(|cell| Some(*cell) == own).unwrap_or(0);
        let target = if forward { cells.get(at + 1) } else { at.checked_sub(1).and_then(|at| cells.get(at)) };
        match target {
            Some(cell) => self.go_to_cell(&(*cell).clone()),
            None if forward => self.add_row(place, place.rows.len(), 0),
            None => Ok(()),
        }
    }

    /// Enter in a cell: go to the cell below, adding a row behind the last.
    pub(crate) fn table_enter(&mut self, place: &Place) -> Result<()> {
        match place.cell(place.row + 1, place.column) {
            Some(cell) => self.go_to_cell(&cell.clone()),
            None => self.add_row(place, place.rows.len(), place.column),
        }
    }

    /// Insert an empty row at `index` and put the caret into its cell in
    /// `column`.
    fn add_row(&mut self, place: &Place, index: usize, column: usize) -> Result<()> {
        let row = empty_row(place.columns().max(1));
        let table = &place.table.id;
        let id = self
            .doc
            .edit(Origin::Local, |edit| edit.insert_tree(Parent::Block(table), index as u32, &row))?;
        let cell =
            self.doc.tree().find(&id).and_then(|row| row.children.get(column).map(|cell| cell.id.clone()));
        match cell {
            Some(cell) => self.go_to_cell(&cell),
            None => Ok(()),
        }
    }

    /// Add a row below the one with the caret, or above it.
    pub fn table_insert_row(&mut self, below: bool) -> Result<()> {
        self.change(false, |editor| {
            let Some(place) = editor.table_place(&Outline::of(&editor.doc)) else { return Ok(()) };
            // Nothing goes above the head: the first row is the head.
            let index = if below { place.row + 1 } else { place.row.max(1) };
            editor.add_row(&place, index, place.column)
        })
    }

    /// Add a column behind the one with the caret, or in front of it.
    pub fn table_insert_column(&mut self, after: bool) -> Result<()> {
        self.change(false, |editor| {
            let Some(place) = editor.table_place(&Outline::of(&editor.doc)) else { return Ok(()) };
            let index = place.column + usize::from(after);
            let align = realign(&place.table, |letters| letters.insert(index.min(letters.len()), '-'));
            let new = editor.doc.edit(Origin::Local, |edit| {
                let mut own = None;
                for (at, row) in place.rows.iter().enumerate() {
                    let cell = edit.insert_block(
                        Parent::Block(&row.id),
                        index as u32,
                        NewBlock::new(kind::TABLE_CELL),
                    )?;
                    if at == place.row {
                        own = Some(cell);
                    }
                }
                if align.is_some() {
                    edit.set_attr(&place.table.id, attr::ALIGN, align)?;
                }
                Ok::<_, EditorError>(own)
            })?;
            match new {
                Some(cell) => editor.go_to_cell(&cell),
                None => Ok(()),
            }
        })
    }

    /// Remove the table and leave an empty paragraph with the caret in its
    /// place.
    fn remove_table(&mut self, place: &Place) -> Result<()> {
        let table = &place.table;
        let paragraph = self.doc.edit(Origin::Local, |edit| {
            let paragraph = edit.insert_block(table.parent(), table.index, NewBlock::new(kind::PARAGRAPH))?;
            edit.remove_block(&table.id)?;
            Ok::<_, EditorError>(paragraph)
        })?;
        self.place_caret(&paragraph, 0)
    }

    /// Remove the table with the caret when none of its cells has text.
    /// Returns whether it did.
    pub(crate) fn remove_empty_table(&mut self, outline: &Outline) -> Result<bool> {
        let Some(place) = self.table_place(outline) else { return Ok(false) };
        let mut cells = place.rows.iter().flat_map(|row| &row.children);
        if !cells.all(|cell| self.doc.inline(cell).is_none_or(|text| text.is_empty())) {
            return Ok(false);
        }
        self.remove_table(&place)?;
        Ok(true)
    }

    /// Remove the row with the caret. The last row takes the table with
    /// it.
    pub fn table_delete_row(&mut self) -> Result<()> {
        self.change(false, |editor| {
            let Some(place) = editor.table_place(&Outline::of(&editor.doc)) else { return Ok(()) };
            if place.rows.len() <= 1 {
                return editor.remove_table(&place);
            }
            let gone = &place.rows[place.row].id;
            editor.doc.edit(Origin::Local, |edit| edit.remove_block(gone))?;
            // The row that moved up, or the one above at the end.
            let next = if place.row + 1 < place.rows.len() { place.row + 1 } else { place.row - 1 };
            match place.cell(next, place.column).or_else(|| place.cell(next, 0)) {
                Some(cell) => editor.go_to_cell(&cell.clone()),
                None => Ok(()),
            }
        })
    }

    /// Remove the column with the caret. The last column takes the table
    /// with it.
    pub fn table_delete_column(&mut self) -> Result<()> {
        self.change(false, |editor| {
            let Some(place) = editor.table_place(&Outline::of(&editor.doc)) else { return Ok(()) };
            if place.columns() <= 1 {
                return editor.remove_table(&place);
            }
            let column = place.column;
            let align = realign(&place.table, |letters| {
                if column < letters.len() {
                    letters.remove(column);
                }
            });
            editor.doc.edit(Origin::Local, |edit| {
                for row in &place.rows {
                    if let Some(cell) = row.children.get(column) {
                        edit.remove_block(cell)?;
                    }
                }
                if align.is_some() {
                    edit.set_attr(&place.table.id, attr::ALIGN, align)?;
                }
                Ok::<_, EditorError>(())
            })?;
            let next = if column + 1 < place.columns() { column + 1 } else { column - 1 };
            match place.cell(place.row, next) {
                Some(cell) => editor.go_to_cell(&cell.clone()),
                None => Ok(()),
            }
        })
    }

    /// Turn a paragraph that says `| a | b |` into a table with that head
    /// and one empty row, and put the caret into the row. Returns whether
    /// the paragraph was such a line.
    pub(crate) fn table_from_line(&mut self, row: &Row, line: &str) -> Result<bool> {
        let Some(inner) = line.trim().strip_prefix('|').and_then(|rest| rest.strip_suffix('|')) else {
            return Ok(false);
        };
        // The importer knows what a head row is, so ask it.
        let markdown = format!("|{inner}|\n|{}\n", "---|".repeat(inner.matches('|').count() + 1));
        let mut blocks = self.syntax.import(&markdown);
        let [table] = blocks.as_mut_slice() else { return Ok(false) };
        if table.kind != kind::TABLE {
            return Ok(false);
        }
        let columns = table.children.first().map_or(1, |head| head.children.len());
        table.children.push(empty_row(columns));
        let id = self.doc.edit(Origin::Local, |edit| {
            let id = edit.insert_tree(row.parent(), row.index, table)?;
            edit.remove_block(&row.id)?;
            Ok::<_, EditorError>(id)
        })?;
        let first = self
            .doc
            .tree()
            .find(&id)
            .and_then(|table| Some(table.children.get(1)?.children.first()?.id.clone()));
        if let Some(cell) = first {
            self.go_to_cell(&cell)?;
        }
        Ok(true)
    }
}

/// A row or a column of a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableAxis {
    Row,
    Column,
}

/// What can be done to the row or the column of the cell with the caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableAction {
    InsertRowAbove,
    InsertRowBelow,
    MoveRowUp,
    MoveRowDown,
    DeleteRow,
    InsertColumnLeft,
    InsertColumnRight,
    MoveColumnLeft,
    MoveColumnRight,
    AlignLeft,
    AlignCenter,
    AlignRight,
    /// Take the alignment of the column away.
    AlignNone,
    DeleteColumn,
    DeleteTable,
}

impl TableAction {
    /// What a menu calls the action.
    pub fn label(self) -> &'static str {
        match self {
            TableAction::InsertRowAbove => "Insert row above",
            TableAction::InsertRowBelow => "Insert row below",
            TableAction::MoveRowUp => "Move row up",
            TableAction::MoveRowDown => "Move row down",
            TableAction::DeleteRow => "Delete row",
            TableAction::InsertColumnLeft => "Insert column left",
            TableAction::InsertColumnRight => "Insert column right",
            TableAction::MoveColumnLeft => "Move column left",
            TableAction::MoveColumnRight => "Move column right",
            TableAction::AlignLeft => "Align left",
            TableAction::AlignCenter => "Align center",
            TableAction::AlignRight => "Align right",
            TableAction::AlignNone => "No alignment",
            TableAction::DeleteColumn => "Delete column",
            TableAction::DeleteTable => "Delete table",
        }
    }
}

/// Where the caret is in a table, for a view that draws controls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TablePosition {
    pub table: BlockId,
    pub row: usize,
    pub column: usize,
    pub rows: usize,
    pub columns: usize,
}

impl Editor {
    /// The table with the caret and the caret's cell in it.
    pub fn table_position(&self) -> Option<TablePosition> {
        let place = self.table_place(&Outline::of(&self.doc))?;
        Some(TablePosition {
            table: place.table.id.clone(),
            row: place.row,
            column: place.column,
            rows: place.rows.len(),
            columns: place.columns(),
        })
    }

    /// Put the caret into the cell at a row and a column of a table.
    /// Returns whether there is such a cell.
    pub fn go_to_table_cell(&mut self, table: &BlockId, row: usize, column: usize) -> Result<bool> {
        let tree = self.doc.tree();
        let cell = tree
            .find(table)
            .filter(|table| table.kind == kind::TABLE)
            .and_then(|table| Some(table.children.get(row)?.children.get(column)?.id.clone()));
        match cell {
            Some(cell) => self.focus_end(&cell).map(|()| true),
            None => Ok(false),
        }
    }

    fn focus_end(&mut self, cell: &BlockId) -> Result<()> {
        self.end_typing();
        self.go_to_cell(cell)
    }

    /// The alignment of the column with the caret: `l`, `c`, `r` or `-`.
    fn column_alignment(place: &Place) -> char {
        match place.table.attrs.get(attr::ALIGN) {
            Some(AttrValue::Str(align)) => align.chars().nth(place.column).unwrap_or('-'),
            _ => '-',
        }
    }

    /// What applies to the row or the column of the cell with the caret,
    /// in the order a menu shows it. Empty outside a table.
    pub fn table_actions(&self, axis: TableAxis) -> Vec<TableAction> {
        use TableAction::*;
        let Some(place) = self.table_place(&Outline::of(&self.doc)) else { return Vec::new() };
        let (row, rows) = (place.row, place.rows.len());
        let (column, columns) = (place.column, place.columns());
        let mut actions = Vec::new();
        let mut offer = |action: TableAction, applies: bool| {
            if applies {
                actions.push(action);
            }
        };
        match axis {
            // The first row is the head, and it stays the first row.
            TableAxis::Row => {
                offer(InsertRowAbove, row > 0);
                offer(InsertRowBelow, true);
                offer(MoveRowUp, row > 1);
                offer(MoveRowDown, row > 0 && row + 1 < rows);
                offer(DeleteRow, row > 0);
            }
            TableAxis::Column => {
                let align = Self::column_alignment(&place);
                offer(InsertColumnLeft, true);
                offer(InsertColumnRight, true);
                offer(MoveColumnLeft, column > 0);
                offer(MoveColumnRight, column + 1 < columns);
                offer(AlignLeft, align != 'l');
                offer(AlignCenter, align != 'c');
                offer(AlignRight, align != 'r');
                offer(AlignNone, align != '-');
                offer(DeleteColumn, columns > 1);
            }
        }
        offer(DeleteTable, true);
        actions
    }

    /// Do one of the actions to the row or column of the cell with the
    /// caret. An action that does not apply there does nothing.
    pub fn table_run(&mut self, action: TableAction) -> Result<()> {
        use TableAction::*;
        let axis = match action {
            InsertRowAbove | InsertRowBelow | MoveRowUp | MoveRowDown | DeleteRow => TableAxis::Row,
            _ => TableAxis::Column,
        };
        if !self.table_actions(axis).contains(&action) {
            return Ok(());
        }
        match action {
            InsertRowAbove => self.table_insert_row(false),
            InsertRowBelow => self.table_insert_row(true),
            MoveRowUp => self.table_move_row(false),
            MoveRowDown => self.table_move_row(true),
            DeleteRow => self.table_delete_row(),
            InsertColumnLeft => self.table_insert_column(false),
            InsertColumnRight => self.table_insert_column(true),
            MoveColumnLeft => self.table_move_column(false),
            MoveColumnRight => self.table_move_column(true),
            AlignLeft => self.table_align('l'),
            AlignCenter => self.table_align('c'),
            AlignRight => self.table_align('r'),
            AlignNone => self.table_align('-'),
            DeleteColumn => self.table_delete_column(),
            DeleteTable => self.change(false, |editor| match editor.table_place(&Outline::of(&editor.doc)) {
                Some(place) => editor.remove_table(&place),
                None => Ok(()),
            }),
        }
    }

    /// Swap the row with the caret with the one below or above it. The
    /// head stays where it is.
    pub fn table_move_row(&mut self, down: bool) -> Result<()> {
        self.change(false, |editor| {
            let Some(place) = editor.table_place(&Outline::of(&editor.doc)) else { return Ok(()) };
            let target = if down { place.row + 1 } else { place.row.wrapping_sub(1) };
            if place.row == 0 || target == 0 || target >= place.rows.len() {
                return Ok(());
            }
            let (id, offset) = editor.caret()?;
            let row = &place.rows[place.row].id;
            editor.doc.edit(Origin::Local, |edit| {
                edit.move_block(row, Parent::Block(&place.table.id), target as u32)
            })?;
            editor.place_caret(&id, offset)
        })
    }

    /// Swap the column with the caret with the one behind or in front of
    /// it, in every row, and its alignment with it.
    pub fn table_move_column(&mut self, right: bool) -> Result<()> {
        self.change(false, |editor| {
            let Some(place) = editor.table_place(&Outline::of(&editor.doc)) else { return Ok(()) };
            let column = place.column;
            let target = if right { column + 1 } else { column.wrapping_sub(1) };
            if target >= place.columns() {
                return Ok(());
            }
            let (id, offset) = editor.caret()?;
            let align = realign(&place.table, |letters| {
                let longest = column.max(target) + 1;
                if letters.len() < longest {
                    letters.resize(longest, '-');
                }
                letters.swap(column, target);
            });
            editor.doc.edit(Origin::Local, |edit| {
                for row in &place.rows {
                    // A short row has nothing to swap.
                    if let (Some(cell), true) = (row.children.get(column), target < row.children.len()) {
                        edit.move_block(cell, Parent::Block(&row.id), target as u32)?;
                    }
                }
                if align.is_some() {
                    edit.set_attr(&place.table.id, attr::ALIGN, align)?;
                }
                Ok::<_, EditorError>(())
            })?;
            editor.place_caret(&id, offset)
        })
    }

    /// Align the column with the caret: `l`, `c`, `r`, or `-` for no
    /// alignment.
    pub fn table_align(&mut self, alignment: char) -> Result<()> {
        if !"lcr-".contains(alignment) {
            return Ok(());
        }
        self.change(false, |editor| {
            let Some(place) = editor.table_place(&Outline::of(&editor.doc)) else { return Ok(()) };
            let mut letters: Vec<char> = match place.table.attrs.get(attr::ALIGN) {
                Some(AttrValue::Str(align)) => align.chars().collect(),
                _ => Vec::new(),
            };
            letters.resize(place.columns().max(letters.len()), '-');
            letters[place.column] = alignment;
            // A table without any alignment says nothing about it.
            let align = letters
                .iter()
                .any(|letter| *letter != '-')
                .then(|| AttrValue::Str(letters.into_iter().collect()));
            let (id, offset) = editor.caret()?;
            editor.doc.edit(Origin::Local, |edit| edit.set_attr(&place.table.id, attr::ALIGN, align))?;
            editor.place_caret(&id, offset)
        })
    }
}

/// The menu of a row or a column of a table: the actions that apply and
/// the one that is highlighted. A view opens it from a handle and draws
/// it.
#[derive(Clone, Debug, Default)]
pub struct TableMenu {
    axis: Option<TableAxis>,
    items: Vec<TableAction>,
    highlight: usize,
}

impl TableMenu {
    /// Open the menu for the row or the column of the cell with the caret.
    pub fn open(&mut self, editor: &Editor, axis: TableAxis) {
        self.items = editor.table_actions(axis);
        self.axis = (!self.items.is_empty()).then_some(axis);
        self.highlight = 0;
    }

    pub fn is_open(&self) -> bool {
        self.axis.is_some()
    }

    pub fn axis(&self) -> Option<TableAxis> {
        self.axis
    }

    pub fn items(&self) -> &[TableAction] {
        &self.items
    }

    pub fn highlight(&self) -> usize {
        self.highlight
    }

    /// Move the highlight up or down, around the ends.
    pub fn step(&mut self, down: bool) {
        let count = self.items.len();
        if count > 0 {
            self.highlight = (self.highlight + if down { 1 } else { count - 1 }) % count;
        }
    }

    /// Run the item at `index` and close the menu.
    pub fn pick(&mut self, editor: &mut Editor, index: usize) -> Result<()> {
        let action = self.items.get(index).copied().filter(|_| self.is_open());
        self.close();
        match action {
            Some(action) => editor.table_run(action),
            None => Ok(()),
        }
    }

    /// Run the highlighted item and close the menu.
    pub fn commit(&mut self, editor: &mut Editor) -> Result<()> {
        self.pick(editor, self.highlight)
    }

    pub fn close(&mut self) {
        self.axis = None;
        self.items.clear();
    }
}
