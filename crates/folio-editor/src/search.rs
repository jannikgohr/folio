//! Find and replace over the text of the document.
//!
//! A match lies inside one block and does not cross an atom. It is found
//! in the content, so Markdown markers never match and a word that is half
//! bold is still one word.

use std::ops::Range;

use folio_model::{BlockId, Inline, Origin, Position, Span, TextKind, Unit};
use regex::{Regex, RegexBuilder};

use crate::buffer::EditorError;
use crate::editor::{Editor, Selection};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    /// Only match whole words.
    pub whole_word: bool,
    /// Read the query as a regular expression. A replacement can then use
    /// `$1` for a group.
    pub regex: bool,
    /// Give a replacement the casing of the text it replaces: all upper,
    /// all lower or a capital in front.
    pub preserve_case: bool,
}

/// A stretch of one block's content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub block: BlockId,
    pub range: Range<u32>,
}

/// The pattern for a query, or `None` for an empty or invalid one.
fn pattern(query: &str, options: &SearchOptions) -> Option<Regex> {
    if query.is_empty() {
        return None;
    }
    let source = if options.regex { query.to_owned() } else { regex::escape(query) };
    let source = if options.whole_word { format!(r"\b(?:{source})\b") } else { source };
    RegexBuilder::new(&source).case_insensitive(!options.case_sensitive).build().ok()
}

/// Call `visit` for each stretch of text in a block's content between its
/// atoms, with the content offset it starts at. Borrows `&str` directly when
/// a stretch is a single text span, and reuses `buf` only when consecutive
/// text spans with different marks need to be joined.
fn for_each_run(content: &Inline, buf: &mut String, mut visit: impl FnMut(u32, &str)) {
    let spans = content.spans();
    let mut offset = 0u32;
    let mut run_start = 0u32;
    buf.clear();
    for (index, span) in spans.iter().enumerate() {
        match span {
            Span::Text { text, .. } => {
                if buf.is_empty() {
                    let next_is_text = matches!(spans.get(index + 1), Some(Span::Text { .. }));
                    if !next_is_text {
                        visit(offset, text);
                    } else {
                        run_start = offset;
                        buf.push_str(text);
                    }
                } else {
                    buf.push_str(text);
                }
                offset += text.len() as u32;
            }
            Span::Atom { .. } => {
                if !buf.is_empty() {
                    visit(run_start, buf);
                    buf.clear();
                }
                offset += 1;
            }
        }
    }
    if !buf.is_empty() {
        visit(run_start, buf);
    }
}

/// Give `replacement` the casing of `found`.
fn with_case_of(found: &str, replacement: &str) -> String {
    let letters = || found.chars().filter(|c| c.is_alphabetic());
    let mut first = replacement.chars();
    if letters().next().is_none() {
        replacement.to_owned()
    } else if letters().all(char::is_uppercase) {
        replacement.to_uppercase()
    } else if letters().all(char::is_lowercase) {
        replacement.to_lowercase()
    } else if letters().next().is_some_and(char::is_uppercase) && letters().skip(1).all(char::is_lowercase) {
        match first.next() {
            Some(c) => c.to_uppercase().chain(first.flat_map(char::to_lowercase)).collect(),
            None => String::new(),
        }
    } else {
        replacement.to_owned()
    }
}

/// The content with a stretch replaced by text that takes the marks of the
/// first replaced unit.
fn replaced(content: &Inline, range: &Range<u32>, text: &str) -> Inline {
    let mut out = Inline::new();
    let mut offset = 0;
    let mut written = false;
    for unit in content.units() {
        if offset >= range.start && offset < range.end {
            if !written {
                out.push_text(text, unit.marks);
                written = true;
            }
        } else {
            out.push_unit(Unit { kind: unit.kind, marks: unit.marks });
        }
        offset += unit.kind.len();
    }
    out
}

impl Editor {
    /// Every match of a query, in reading order.
    pub fn find(&self, query: &str, options: &SearchOptions) -> Vec<Match> {
        let Some(pattern) = pattern(query, options) else { return Vec::new() };
        let schema = self.doc.schema();
        let tree = self.doc.tree();
        let mut matches = Vec::new();
        let mut buf = String::new();
        for node in tree.iter() {
            if schema.spec(&node.kind).text == TextKind::None {
                continue;
            }
            for_each_run(&node.text, &mut buf, |start, text| {
                // A pattern that matches nothing at all would match at
                // every place. Those are not matches.
                matches.extend(pattern.find_iter(text).filter(|found| !found.is_empty()).map(|found| {
                    Match {
                        block: node.id.clone(),
                        range: start + found.start() as u32..start + found.end() as u32,
                    }
                }));
            });
        }
        matches
    }

    /// Select a match, so that it is on the screen and typing replaces it.
    pub fn select_match(&mut self, found: &Match) -> Result<(), EditorError> {
        self.select(&Selection {
            anchor: Position::new(found.block.clone(), found.range.start, folio_model::Affinity::After),
            head: Position::new(found.block.clone(), found.range.end, folio_model::Affinity::Before),
        })
    }

    /// What a match is replaced with: the replacement as it is, or with
    /// the groups of a regular expression filled in and the casing of the
    /// match.
    fn replacement_for(
        compiled: Option<&Regex>,
        found: &str,
        replacement: &str,
        options: &SearchOptions,
    ) -> String {
        let mut text = replacement.to_owned();
        if let Some(pattern) = compiled
            && let Some(groups) = pattern.captures(found)
        {
            text.clear();
            groups.expand(replacement, &mut text);
        }
        if options.preserve_case { with_case_of(found, &text) } else { text }
    }

    /// Replace every match of a query. This is one step for undo. Returns
    /// how many were replaced.
    pub fn replace_all(
        &mut self,
        query: &str,
        replacement: &str,
        options: &SearchOptions,
    ) -> Result<usize, EditorError> {
        let matches = self.find(query, options);
        self.replace_matches(&matches, query, replacement, options)?;
        Ok(matches.len())
    }

    /// Replace a stretch of a block with text, as one step, and put the
    /// caret behind it.
    pub(crate) fn replace_range(&mut self, found: &Match, text: &str) -> Result<(), EditorError> {
        self.replace_matches(std::slice::from_ref(found), "", text, &SearchOptions::default())
    }

    /// Replace one match and put the caret behind it.
    pub fn replace_match(
        &mut self,
        found: &Match,
        query: &str,
        replacement: &str,
        options: &SearchOptions,
    ) -> Result<(), EditorError> {
        self.replace_matches(std::slice::from_ref(found), query, replacement, options)
    }

    fn replace_matches(
        &mut self,
        matches: &[Match],
        query: &str,
        replacement: &str,
        options: &SearchOptions,
    ) -> Result<(), EditorError> {
        let Some(last) = matches.last() else { return Ok(()) };
        let compiled = if options.regex { pattern(query, options) } else { None };
        self.change(false, |editor| {
            let mut caret = Position::new(last.block.clone(), last.range.start, folio_model::Affinity::After);
            // Back to front, so that the offsets of earlier matches in the
            // same block stay true.
            let mut edits: Vec<(BlockId, Inline)> = Vec::new();
            for found in matches.iter().rev() {
                let content = match edits.last() {
                    Some((block, content)) if block == &found.block => content.clone(),
                    _ => editor.doc.inline(&found.block).unwrap_or_default(),
                };
                let old: String = content.slice(found.range.clone()).plain_text();
                let text = Self::replacement_for(compiled.as_ref(), &old, replacement, options);
                if found == last {
                    caret.offset = found.range.start + text.len() as u32;
                } else if found.block == last.block {
                    // A replacement in front of the caret moves it along.
                    caret.offset = caret.offset + text.len() as u32 - (found.range.end - found.range.start);
                }
                let content = replaced(&content, &found.range, &text);
                match edits.last_mut() {
                    Some((block, slot)) if block == &found.block => *slot = content,
                    _ => edits.push((found.block.clone(), content)),
                }
            }
            editor.doc.edit(Origin::Local, |edit| {
                edits.iter().try_for_each(|(block, content)| edit.set_inline(block, content))
            })?;
            editor.place(&Selection::caret(caret))
        })
    }
}

/// The state of a find bar: what is typed into it, what it found and which
/// match is the current one. A view draws it and sends it keys.
#[derive(Clone, Debug, Default)]
pub struct FindBar {
    pub query: String,
    pub replacement: String,
    pub options: SearchOptions,
    /// Typing goes to the replacement, not to the query.
    pub in_replacement: bool,
    matches: Vec<Match>,
    current: Option<usize>,
}

impl FindBar {
    /// A bar that looks for `query`, such as the text that was selected
    /// when it opened.
    pub fn new(query: impl Into<String>, editor: &Editor) -> Self {
        let mut bar = FindBar { query: query.into(), ..FindBar::default() };
        bar.search(editor);
        bar
    }

    pub fn matches(&self) -> &[Match] {
        &self.matches
    }

    /// The match that Enter replaces, as an index into [`FindBar::matches`].
    pub fn current(&self) -> Option<usize> {
        self.current
    }

    /// Look again, after the query, an option or the document changed. The
    /// current match becomes the first one at or behind the caret.
    pub fn search(&mut self, editor: &Editor) {
        self.matches = editor.find(&self.query, &self.options);
        if self.matches.is_empty() {
            self.current = None;
            return;
        }
        let Some(selection) = editor.selection() else {
            self.current = Some(0);
            return;
        };
        let start = if selection.anchor.block == selection.head.block {
            selection.anchor.offset.min(selection.head.offset)
        } else {
            selection.head.offset
        };
        let tree = editor.doc().tree();
        // `self.matches` is already in document order, so one forward walk
        // finds the first match at or behind the caret without rescanning.
        let mut at = 0;
        for node in tree.iter() {
            if node.id == selection.head.block {
                while at < self.matches.len()
                    && self.matches[at].block == node.id
                    && self.matches[at].range.start < start
                {
                    at += 1;
                }
                self.current = Some(if at < self.matches.len() { at } else { 0 });
                return;
            }
            while at < self.matches.len() && self.matches[at].block == node.id {
                at += 1;
            }
        }
        self.current = Some(0);
    }

    /// Type into the field that has the caret.
    pub fn insert(&mut self, text: &str, editor: &Editor) {
        if self.in_replacement {
            self.replacement.push_str(text);
        } else {
            self.query.push_str(text);
            self.search(editor);
        }
    }

    /// Delete the last character of the field that has the caret.
    pub fn backspace(&mut self, editor: &Editor) {
        if self.in_replacement {
            self.replacement.pop();
        } else {
            self.query.pop();
            self.search(editor);
        }
    }

    /// Go to the next or the previous match, around the ends, and select
    /// it.
    pub fn step(&mut self, editor: &mut Editor, forward: bool) -> Result<(), EditorError> {
        let count = self.matches.len();
        let Some(current) = self.current.filter(|_| count > 0) else { return Ok(()) };
        // The first step goes to the current match itself when it is not
        // selected yet.
        let selected = editor.selection().is_some_and(|selection| {
            let found = &self.matches[current];
            selection.anchor.block == found.block
                && selection.head.block == found.block
                && selection.anchor.offset.min(selection.head.offset) == found.range.start
                && selection.anchor.offset.max(selection.head.offset) == found.range.end
        });
        let next = match (selected, forward) {
            (false, _) => current,
            (true, true) => (current + 1) % count,
            (true, false) => (current + count - 1) % count,
        };
        self.current = Some(next);
        editor.select_match(&self.matches[next])
    }

    /// Replace the current match and go on to the next one.
    pub fn replace(&mut self, editor: &mut Editor) -> Result<(), EditorError> {
        let Some(found) = self.current.and_then(|current| self.matches.get(current)).cloned() else {
            return Ok(());
        };
        editor.replace_match(&found, &self.query, &self.replacement, &self.options)?;
        self.search(editor);
        if self.current.is_some() {
            self.step(editor, true)?;
        }
        Ok(())
    }

    /// Replace every match. Returns how many there were.
    pub fn replace_all(&mut self, editor: &mut Editor) -> Result<usize, EditorError> {
        let count = editor.replace_all(&self.query, &self.replacement, &self.options)?;
        self.search(editor);
        Ok(count)
    }
}
