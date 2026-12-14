//! Diagnostics from the host: spelling, grammar, broken links, whatever
//! it checks for.
//!
//! The editor cuts the document into segments, one per block of prose,
//! and says which parts of each are not prose. The host checks them when
//! and where it likes, also on another thread or over a network, and hands
//! the findings back with the text it checked. The editor attaches each
//! finding to the content, so it follows edits, and drops it when its text
//! is gone. Nothing here changes the document. A fix is applied only when
//! the user asks for it.

use std::ops::Range;

use folio_model::{Affinity, BlockId, MarkValue, Marks, Position, StickyPosition, TextKind, UnitKind, mark};

use crate::buffer::EditorError;
use crate::editor::{Editor, Selection};

/// The text of one block for a checker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub block: BlockId,
    /// The block's content as text. An atom, such as a wikilink, is the one
    /// character [`ATOM`], so offsets into this text are content offsets.
    pub text: String,
    /// The parts that are not prose: code, atoms and the text of links to
    /// unchecked addresses. A finding that touches one is dropped.
    pub skips: Vec<Range<u32>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Hint,
}

/// One finding of a checker in a segment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// Where in the segment's text, in bytes.
    pub range: Range<u32>,
    pub severity: Severity,
    pub message: String,
    /// Texts the range can be replaced with, the best one first.
    pub fixes: Vec<String>,
    /// The checker that found it.
    pub source: String,
}

/// A finding where it is in the document now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub block: BlockId,
    pub range: Range<u32>,
    pub severity: Severity,
    pub message: String,
    pub fixes: Vec<String>,
    pub source: String,
}

/// A finding attached to the content it is about.
#[derive(Clone, Debug)]
pub(crate) struct Stuck {
    start: StickyPosition,
    end: StickyPosition,
    finding: Finding,
}

/// Stands for an atom in the text of a segment. It is one byte long, as an
/// atom is one unit of content, so offsets into the text are content
/// offsets. It is no letter, so a checker passes over it.
pub const ATOM: char = '\u{1a}';

/// Where a range of `old` is in `new`, when the two differ by one change in
/// the middle, which is what typing does. A range that the change touches
/// has no place: its text is not what was checked.
fn carry(old: &str, new: &str, range: &Range<u32>) -> Option<Range<u32>> {
    let (start, end) = (range.start as usize, range.end as usize);
    let front = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    let most = old.len().min(new.len()) - front;
    let back = old.bytes().rev().zip(new.bytes().rev()).take(most).take_while(|(a, b)| a == b).count();
    let changed = front..old.len() - back;
    if end <= changed.start {
        Some(range.clone())
    } else if start >= changed.end {
        let moved = |offset: usize| (offset + new.len() - old.len()) as u32;
        Some(moved(start)..moved(end))
    } else {
        None
    }
}

fn segment_of(block: &BlockId, content: &folio_model::Inline, unchecked_links: &[String]) -> Option<Segment> {
    let mut text = String::new();
    let mut skips: Vec<Range<u32>> = Vec::new();
    let mut offset = 0;
    let mut prose = false;
    for unit in content.units() {
        text.push(match unit.kind {
            UnitKind::Char(c) => c,
            UnitKind::Atom(_) => ATOM,
        });
        let end = offset + unit.kind.len();
        let skipped = matches!(unit.kind, UnitKind::Atom(_))
            || unit.marks.contains_key(mark::CODE)
            || unchecked_link(unit.marks, unchecked_links);
        if skipped {
            match skips.last_mut() {
                Some(last) if last.end == offset => last.end = end,
                _ => skips.push(offset..end),
            }
        } else if matches!(unit.kind, UnitKind::Char(c) if !c.is_whitespace()) {
            prose = true;
        }
        offset = end;
    }
    if !prose {
        return None;
    }
    Some(Segment { block: block.clone(), text, skips })
}

fn unchecked_link(marks: &Marks, unchecked_links: &[String]) -> bool {
    let Some(MarkValue::Attrs(attrs)) = marks.get(mark::LINK) else { return false };
    attrs
        .get("href")
        .is_some_and(|href| unchecked_links.iter().any(|prefix| href.starts_with(prefix.as_str())))
}

impl Editor {
    /// The prose of the document, block by block, for a checker. Code
    /// blocks and other blocks without marks are left out, and so are
    /// blocks without any text. The text of a link whose address starts
    /// with one of `unchecked_links` is not prose, like a link to a note.
    pub fn segments(&self, unchecked_links: &[String]) -> Vec<Segment> {
        let schema = self.doc.schema().clone();
        self.doc
            .tree()
            .iter()
            .filter(|node| schema.spec(&node.kind).text == TextKind::Rich)
            .filter_map(|node| segment_of(&node.id, &node.text, unchecked_links))
            .collect()
    }

    /// The segment of one block, or `None` when it has nothing to check.
    pub fn segment(&self, block: &BlockId, unchecked_links: &[String]) -> Option<Segment> {
        let kind = self.doc.kind(block)?;
        (self.doc.schema().spec(&kind).text == TextKind::Rich)
            .then(|| self.doc.inline(block))
            .flatten()
            .and_then(|content| segment_of(block, &content, unchecked_links))
    }

    /// Take in what a checker found in a segment, in place of what was
    /// known about that block. `checked` is the segment the checker was
    /// given. If the block was edited since, each finding moves to where
    /// its text is now, or is dropped when that text was changed.
    pub fn set_diagnostics(&mut self, checked: &Segment, findings: Vec<Finding>) {
        self.diagnostics.retain(|stuck| stuck.start.block() != &checked.block);
        let Some(now) = self.segment(&checked.block, &[]) else { return };
        for finding in findings {
            let range = &finding.range;
            let inside = range.start < range.end
                && range.end as usize <= checked.text.len()
                && !checked.skips.iter().any(|skip| skip.start < range.end && range.start < skip.end);
            let (true, Some(Range { start, end })) = (inside, carry(&checked.text, &now.text, range)) else {
                continue;
            };
            let place =
                |offset, affinity| self.doc.stick(&Position::new(checked.block.clone(), offset, affinity));
            // The ends hold on to the text between them.
            if let (Ok(start), Ok(end)) = (place(start, Affinity::After), place(end, Affinity::Before)) {
                self.diagnostics.push(Stuck { start, end, finding });
            }
        }
    }

    /// Forget every finding, as when checking is turned off.
    pub fn clear_diagnostics(&mut self) {
        self.diagnostics.clear();
    }

    /// The findings where they are now, in the order they were handed in.
    /// One whose text is gone is not among them.
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        self.diagnostics
            .iter()
            .filter_map(|stuck| {
                let (start, end) = (self.doc.resolve(&stuck.start)?, self.doc.resolve(&stuck.end)?);
                (start.offset < end.offset).then(|| Diagnostic {
                    block: start.block,
                    range: start.offset..end.offset,
                    severity: stuck.finding.severity,
                    message: stuck.finding.message.clone(),
                    fixes: stuck.finding.fixes.clone(),
                    source: stuck.finding.source.clone(),
                })
            })
            .collect()
    }

    /// The finding the caret is in or next to.
    pub fn diagnostic_at_caret(&self) -> Option<Diagnostic> {
        let caret = self.selection().filter(Selection::is_caret)?.head;
        self.diagnostics().into_iter().find(|found| {
            found.block == caret.block && found.range.start <= caret.offset && caret.offset <= found.range.end
        })
    }

    /// Replace the text of a finding with `text`, one of its fixes or any
    /// other, and forget the finding. Returns whether the finding was still
    /// there.
    pub fn apply_fix(&mut self, diagnostic: &Diagnostic, text: &str) -> Result<bool, EditorError> {
        // The finding may have moved or gone since the caller read it.
        let Some(index) = self.diagnostics().iter().position(|other| other == diagnostic) else {
            return Ok(false);
        };
        // `diagnostics` leaves out findings whose text is gone, so count
        // the same way to find the one that is stored.
        let stored = self
            .diagnostics
            .iter()
            .enumerate()
            .filter(|(_, stuck)| {
                matches!((self.doc.resolve(&stuck.start), self.doc.resolve(&stuck.end)),
                    (Some(start), Some(end)) if start.offset < end.offset)
            })
            .nth(index)
            .map(|(at, _)| at);
        if let Some(at) = stored {
            self.diagnostics.remove(at);
        }
        let found = crate::search::Match { block: diagnostic.block.clone(), range: diagnostic.range.clone() };
        self.replace_range(&found, text)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::carry;

    #[test]
    fn ranges_move_with_an_edit_in_front_of_them() {
        // Text typed in front moves the range along.
        assert_eq!(carry("a teh b", "xx a teh b", &(2..5)), Some(5..8));
        assert_eq!(carry("a teh b", "a teh b!", &(2..5)), Some(2..5));
        assert_eq!(carry("a teh b", "a teh xb", &(2..5)), Some(2..5));
        // Text removed in front moves it back.
        assert_eq!(carry("xx a teh b", "a teh b", &(5..8)), Some(2..5));
        // A range the change touches has no place.
        assert_eq!(carry("a teh b", "a the b", &(2..5)), None);
        assert_eq!(carry("a teh b", "a te b", &(2..5)), None);
        assert_eq!(carry("a teh b", "a txeh b", &(2..5)), None);
        assert_eq!(carry("same", "same", &(1..3)), Some(1..3));
    }
}
