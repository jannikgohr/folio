//! The selection toolbar and the link popover.
//!
//! Both are state for a view to draw. The toolbar has no state of its own:
//! what it offers follows from the selection. The popover holds the
//! address that is being typed.

use std::collections::BTreeMap;

use folio_model::{MarkValue, mark};

use crate::buffer::EditorError;
use crate::commands::{Part, parts_have};
use crate::editor::Editor;

/// What a link says: its address as `href` and maybe a `title`.
type LinkAttrs = BTreeMap<String, String>;

/// A button of the selection toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarItem {
    Bold,
    Italic,
    Strike,
    Code,
    /// Opens the link popover.
    Link,
}

impl ToolbarItem {
    pub const ALL: [ToolbarItem; 5] =
        [ToolbarItem::Bold, ToolbarItem::Italic, ToolbarItem::Strike, ToolbarItem::Code, ToolbarItem::Link];

    /// The mark the button stands for.
    pub fn mark(self) -> &'static str {
        match self {
            ToolbarItem::Bold => mark::STRONG,
            ToolbarItem::Italic => mark::EM,
            ToolbarItem::Strike => mark::STRIKE,
            ToolbarItem::Code => mark::CODE,
            ToolbarItem::Link => mark::LINK,
        }
    }

    /// A short label for a button.
    pub fn label(self) -> &'static str {
        match self {
            ToolbarItem::Bold => "B",
            ToolbarItem::Italic => "I",
            ToolbarItem::Strike => "S",
            ToolbarItem::Code => "<>",
            ToolbarItem::Link => "Link",
        }
    }
}

impl Editor {
    /// The buttons of the selection toolbar, each with whether all of the
    /// selection has its mark. Empty when no text that takes marks is
    /// selected, which is when there is no toolbar.
    pub fn toolbar(&self) -> Vec<(ToolbarItem, bool)> {
        let Ok(parts) = self.selected_parts() else { return Vec::new() };
        if parts.is_empty() {
            return Vec::new();
        }
        ToolbarItem::ALL.into_iter().map(|item| (item, parts_have(&parts, item.mark()))).collect()
    }

    /// The link the popover would edit: the units it covers and the
    /// address it has now. That is the selection, or without one the link
    /// around the caret.
    fn link_target(&self) -> Option<(Vec<Part>, Option<LinkAttrs>)> {
        let attrs = |part: &Part| match part.1.units().get(part.2.start)?.marks.get(mark::LINK)? {
            MarkValue::Attrs(attrs) => Some(attrs.clone()),
            MarkValue::On => None,
        };
        let parts = self.selected_parts().ok()?;
        if let Some(first) = parts.first() {
            let attrs = attrs(first);
            return Some((parts, attrs));
        }
        if self.selection().is_some_and(|selection| !selection.is_caret()) {
            return None;
        }
        // The stretch of units around the caret that share one link.
        let (id, offset) = self.caret().ok()?;
        let content = self.doc.inline(&id)?;
        let units = content.units();
        let mut starts = Vec::with_capacity(units.len());
        let mut at = 0;
        for unit in &units {
            starts.push(at);
            at += unit.kind.len();
        }
        let link = |index: usize| units.get(index).and_then(|unit| unit.marks.get(mark::LINK));
        // The unit behind the caret, or the one in front at the end of a
        // link.
        let behind = starts.iter().position(|start| *start >= offset).unwrap_or(units.len());
        let here = [Some(behind), behind.checked_sub(1)]
            .into_iter()
            .flatten()
            .find(|index| link(*index).is_some())?;
        let value = link(here)?.clone();
        let mut range = here..here + 1;
        while range.start > 0 && link(range.start - 1) == Some(&value) {
            range.start -= 1;
        }
        while link(range.end) == Some(&value) {
            range.end += 1;
        }
        drop(units);
        let part = (id, content, range);
        let attrs = attrs(&part);
        Some((vec![part], attrs))
    }

    /// Put an image at the caret, in the place of what is selected.
    pub fn insert_image(&mut self, src: &str, alt: &str) -> Result<(), EditorError> {
        let mut atom = folio_model::Atom::new(folio_markdown::atom::IMAGE).with("src", src);
        if !alt.is_empty() {
            atom = atom.with("alt", alt);
        }
        let mut image = folio_model::Inline::new();
        image.push_atom(atom, &folio_model::Marks::new());
        // As Markdown, so that it lands in whatever block has the caret.
        let markdown = self.syntax.serialize_inline(&image);
        self.paste(&markdown)
    }

    /// Put a link to `href` that shows `text` at the caret, in the place of
    /// what is selected, such as for a file the host kept.
    pub fn insert_link(&mut self, href: &str, text: &str) -> Result<(), EditorError> {
        let attrs = BTreeMap::from([("href".to_owned(), href.to_owned())]);
        let marks = folio_model::Marks::from([(mark::LINK.to_owned(), MarkValue::Attrs(attrs))]);
        let mut link = folio_model::Inline::new();
        link.push_text(text, &marks);
        let markdown = self.syntax.serialize_inline(&link);
        self.paste(&markdown)
    }

    /// Move what is selected to `target`, as one step for undo. This is
    /// what dragging a picture or selected text does. A target that the
    /// delete would take along moves nothing: one inside the selection, and
    /// across blocks one in a block that goes or that merges into the
    /// first. A selection across a table does not move. Returns whether
    /// anything moved.
    pub fn move_selection_to(&mut self, target: &folio_model::Position) -> Result<bool, EditorError> {
        if !self.has_range() {
            return Ok(false);
        }
        let outline = crate::commands::Outline::of(&self.doc);
        let (start, end) = self.ordered_selection(&outline)?;
        let (first, last, at) =
            (outline.find(&start.block)?, outline.find(&end.block)?, outline.find(&target.block)?);
        // Moved as Markdown, cells would come back as blocks of their own.
        let in_table = |row: &crate::commands::Row| {
            [folio_model::kind::TABLE, folio_model::kind::TABLE_ROW, folio_model::kind::TABLE_CELL]
                .iter()
                .any(|kind| row.is(kind))
        };
        let lost = if first == last {
            at == first && (start.offset..=end.offset).contains(&target.offset)
        } else {
            outline.rows[first..=last].iter().any(in_table)
                || (first..=last).contains(&at) && !(at == first && target.offset < start.offset)
        };
        if lost {
            return Ok(false);
        }
        let markdown = self.selected_markdown();
        let sticky = self.doc.stick(target)?;
        self.one_step(|editor| {
            editor.delete_selection()?;
            let Some(target) = editor.doc.resolve(&sticky) else { return Ok(false) };
            editor.focus(&target)?;
            editor.paste(&markdown)?;
            Ok(true)
        })
    }

    /// Keep a file with the host and put it at the caret as an image.
    /// Returns whether the host kept it.
    pub fn insert_asset(
        &mut self,
        assets: &dyn crate::Assets,
        name: &str,
        bytes: &[u8],
    ) -> Result<bool, EditorError> {
        match assets.store(name, bytes) {
            Some(src) => self.insert_image(&src, "").map(|()| true),
            None => Ok(false),
        }
    }

    /// The address of the link at the selection or around the caret.
    pub fn link_href(&self) -> Option<String> {
        self.link_target()?.1?.get("href").cloned()
    }

    /// Make the selection a link to `href`, or point the link around the
    /// caret there. `None` or an empty address takes the link away.
    /// Returns whether there was something to link.
    pub fn set_link(&mut self, href: Option<&str>) -> Result<bool, EditorError> {
        let Some((parts, attrs)) = self.link_target() else { return Ok(false) };
        let value = href.filter(|href| !href.trim().is_empty()).map(|href| {
            // A title the link had stays with it.
            let mut attrs = attrs.unwrap_or_default();
            attrs.insert("href".to_owned(), href.trim().to_owned());
            MarkValue::Attrs(attrs)
        });
        self.change(false, |editor| {
            editor.write_mark(&parts, mark::LINK, value.as_ref())?;
            editor.refresh();
            Ok(true)
        })
    }
}

/// The popover that edits the address of a link. While it is open it
/// takes the keyboard.
#[derive(Clone, Debug, Default)]
pub struct LinkPopover {
    open: bool,
    /// The address as typed so far.
    pub href: String,
    /// There was a link already, so there is one to remove.
    existing: bool,
}

impl LinkPopover {
    /// Open on the selection or on the link around the caret. Returns
    /// whether there is anything to link.
    pub fn open(&mut self, editor: &Editor) -> bool {
        let Some((_, attrs)) = editor.link_target() else {
            self.close();
            return false;
        };
        self.existing = attrs.is_some();
        self.href = attrs.and_then(|attrs| attrs.get("href").cloned()).unwrap_or_default();
        self.open = true;
        true
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Whether the popover edits a link that exists.
    pub fn is_existing(&self) -> bool {
        self.open && self.existing
    }

    /// Type into the address. A line break has no place in it.
    pub fn insert(&mut self, text: &str) {
        self.href.extend(text.chars().filter(|c| !c.is_control()));
    }

    pub fn backspace(&mut self) {
        self.href.pop();
    }

    /// Write the address to the document and close. An empty address
    /// takes the link away.
    pub fn commit(&mut self, editor: &mut Editor) -> Result<(), EditorError> {
        let open = std::mem::take(&mut self.open);
        if open {
            editor.set_link(Some(&self.href))?;
        }
        Ok(())
    }

    /// Take the link away and close.
    pub fn remove(&mut self, editor: &mut Editor) -> Result<(), EditorError> {
        let open = std::mem::take(&mut self.open);
        if open {
            editor.set_link(None)?;
        }
        Ok(())
    }

    pub fn close(&mut self) {
        self.open = false;
    }
}
