//! The slash menu: `/` at the start of a block offers what the block can
//! become and what can be put in its place.
//!
//! It is one more trigger of the completion menu, so a view that draws
//! that menu draws this one. The items below are built in. A host adds its
//! own through [`CompletionSource`](crate::CompletionSource).

use folio_markdown::attr;
use folio_model::{AttrValue, Attrs, Block, NewBlock, Origin, Parent, kind};

use crate::buffer::EditorError;
use crate::commands::Outline;
use crate::complete::{Action, CompletionItem};
use crate::editor::Editor;

/// What picking an item of the slash menu does to the block at the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockCommand {
    /// Change the kind of the block and set its attributes.
    TurnInto { kind: String, attrs: Attrs },
    /// Put the block into a new quote.
    Quote,
    /// Put a divider in the place of an empty paragraph, or behind the
    /// block.
    Divider,
    /// Put a table of two columns in the place of an empty paragraph, or
    /// behind the block.
    Table,
    /// Put an empty block in the place of an empty paragraph, or behind
    /// the block, and the caret into it.
    Insert { kind: String, attrs: Attrs },
}

/// The built-in items whose label or other names match the query.
pub fn slash_items(query: &str) -> Vec<CompletionItem> {
    let turn = |kind: &str, attrs: &[(&str, AttrValue)]| BlockCommand::TurnInto {
        kind: kind.to_owned(),
        attrs: attrs.iter().map(|(key, value)| ((*key).to_owned(), value.clone())).collect(),
    };
    let level = |level: i64| turn(kind::HEADING, &[(attr::LEVEL, AttrValue::Int(level))]);
    let diagram = BlockCommand::Insert {
        kind: kind::CODE_BLOCK.to_owned(),
        attrs: [(attr::INFO.to_owned(), AttrValue::from("mermaid"))].into_iter().collect(),
    };
    // The label, other names to find it by, and what it does.
    let all: [(&str, &[&str], BlockCommand); 16] = [
        ("Text", &["paragraph", "plain"], turn(kind::PARAGRAPH, &[])),
        ("Heading 1", &["h1", "title"], level(1)),
        ("Heading 2", &["h2"], level(2)),
        ("Heading 3", &["h3"], level(3)),
        ("Heading 4", &["h4"], level(4)),
        ("Heading 5", &["h5"], level(5)),
        ("Heading 6", &["h6"], level(6)),
        ("Bullet list", &["list", "unordered", "ul"], turn(kind::LIST_ITEM, &[])),
        (
            "Numbered list",
            &["list", "ordered", "ol"],
            turn(kind::LIST_ITEM, &[(attr::ORDERED, AttrValue::Bool(true))]),
        ),
        (
            "Task list",
            &["list", "todo", "checkbox"],
            turn(kind::LIST_ITEM, &[(attr::CHECKED, AttrValue::Bool(false))]),
        ),
        ("Quote", &["blockquote", "citation"], BlockCommand::Quote),
        ("Code block", &["fence", "pre"], turn(kind::CODE_BLOCK, &[])),
        ("Math block", &["formula", "equation", "latex"], turn(kind::MATH, &[])),
        ("Mermaid diagram", &["chart", "flowchart"], diagram),
        ("Divider", &["hr", "rule", "line", "separator"], BlockCommand::Divider),
        ("Table", &["grid"], BlockCommand::Table),
    ];
    all.into_iter()
        .filter(|(label, names, _)| slash_matches(label, names, query))
        .map(|(label, _, command)| CompletionItem {
            label: label.to_owned(),
            action: Action::Command(command),
        })
        .collect()
}

/// Whether an item of the slash menu with this label and other names
/// matches the query.
pub fn slash_matches(label: &str, names: &[&str], query: &str) -> bool {
    let (label, query) = (label.to_lowercase(), query.to_lowercase());
    label.split(' ').any(|word| word.starts_with(&query))
        || label.replace(' ', "").starts_with(&query)
        || names.iter().any(|name| name.starts_with(&query))
}

impl Editor {
    /// Take the trigger at the caret away and run a command on its block,
    /// as one step for undo. Returns whether there was a trigger.
    pub fn commit_command(&mut self, command: &BlockCommand) -> Result<bool, EditorError> {
        let Some(trigger) = self.trigger() else { return Ok(false) };
        self.change(false, |editor| {
            let buffer = editor.buffer.as_mut().ok_or(EditorError::NoFocus)?;
            buffer.replace(&mut editor.doc, trigger.start..trigger.end, "")?;
            editor.run_command(command)
        })?;
        Ok(true)
    }

    pub(crate) fn run_command(&mut self, command: &BlockCommand) -> Result<(), EditorError> {
        let (id, offset) = self.caret()?;
        let outline = Outline::of(&self.doc);
        let row = outline.row(&id)?;
        let block = match command {
            BlockCommand::TurnInto { kind, attrs } => {
                self.turn_into_at(row, kind, attrs.clone())?;
                return self.place_caret(&id, offset);
            }
            BlockCommand::Quote => {
                self.doc.edit(Origin::Local, |edit| {
                    let quote = edit.insert_block(row.parent(), row.index, NewBlock::new(kind::QUOTE))?;
                    edit.move_block(&id, Parent::Block(&quote), 0)
                })?;
                return self.place_caret(&id, offset);
            }
            BlockCommand::Divider => Block::new(kind::DIVIDER),
            BlockCommand::Table => crate::table::empty_table(2),
            BlockCommand::Insert { kind, attrs } => {
                Block { attrs: attrs.clone(), ..Block::new(kind.as_str()) }
            }
        };
        // An empty paragraph gives its place to the new block. Any other
        // block keeps its place and the new one follows it.
        let empty = row.is(kind::PARAGRAPH)
            && row.children.is_empty()
            && self.doc.inline(&id).is_none_or(|text| text.is_empty());
        let next_sibling = |outline: &Outline, row: &crate::commands::Row| {
            outline
                .rows
                .iter()
                .find(|other| other.parent == row.parent && other.index == row.index + 1)
                .map(|row| row.id.clone())
        };
        let is_last = next_sibling(&outline, row).is_none();
        let (new, after) = self.doc.edit(Origin::Local, |edit| {
            let index = if empty { row.index } else { row.index + 1 };
            let new = edit.insert_tree(row.parent(), index, &block)?;
            let mut after = None;
            match command {
                // A table or a new block takes the caret, so the paragraph
                // can go.
                BlockCommand::Table | BlockCommand::Insert { .. } if empty => edit.remove_block(&id)?,
                // Behind a divider at the end there has to be a place to
                // go on writing.
                BlockCommand::Divider if !empty && is_last => {
                    after = Some(edit.insert_tree(row.parent(), index + 1, &Block::new(kind::PARAGRAPH))?);
                }
                _ => {}
            }
            Ok::<_, EditorError>((new, after))
        })?;
        match command {
            BlockCommand::Table => {
                let tree = self.doc.tree();
                let cell = tree
                    .find(&new)
                    .and_then(|table| Some(table.children.first()?.children.first()?.id.clone()));
                match cell {
                    Some(cell) => self.place_caret(&cell, 0),
                    None => Ok(()),
                }
            }
            BlockCommand::Insert { .. } => self.place_caret(&new, 0),
            _ if empty => self.place_caret(&id, 0),
            _ => {
                let next = after.or_else(|| {
                    let outline = Outline::of(&self.doc);
                    let divider = outline.row(&new).ok()?;
                    next_sibling(&outline, divider)
                });
                match next.filter(|next| self.has_text(next)) {
                    Some(next) => self.place_caret(&next, 0),
                    None => self.place_caret(&id, offset),
                }
            }
        }
    }

    fn has_text(&self, block: &folio_model::BlockId) -> bool {
        let kind = self.doc.kind(block).unwrap_or_default();
        self.doc.schema().spec(&kind).text != folio_model::TextKind::None
    }
}
