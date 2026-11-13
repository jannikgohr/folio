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

/// An empty row of a table with `columns` cells.
/// A table with a head and one row, all cells empty.
pub(crate) fn empty_table(columns: usize) -> Block {
    Block::new(kind::TABLE).children(vec![empty_row(columns), empty_row(columns)])
}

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
