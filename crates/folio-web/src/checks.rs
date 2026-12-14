//! Text checking for the host: the prose of the note in segments, and
//! what the host's checkers found in them, underlined in the view.
//!
//! Segments and findings use offsets of their own. Each segment starts one
//! unit behind the end of the one before, so a finding says by its offsets
//! which segment it is in. They are UTF-16 code units, and none of them is
//! a place in the view's text.

use std::collections::HashMap;
use std::ops::Range;

use folio_editor::{Diagnostic, Finding, Segment, Severity};
use folio_model::{Affinity, BlockId};
use serde::{Deserialize, Serialize};

use crate::{DecorationView, Session, ViewUpdate};

/// Stands for a run of what is not prose, such as code or a link to a note.
const OBJECT: char = '\u{fffc}';

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CheckSegment {
    pub from: usize,
    pub to: usize,
    pub text: String,
}

/// The segments of one check. A newer check takes the place of this one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CheckRun {
    pub run: u32,
    pub segments: Vec<CheckSegment>,
}

/// A finding of the host's checker, in the offsets of the segments.
#[derive(Clone, Debug, Deserialize)]
pub struct CheckFinding {
    pub from: usize,
    pub to: usize,
    pub kind: String,
    pub message: String,
    #[serde(default)]
    pub replacements: Vec<String>,
    #[serde(default)]
    pub source: String,
}

/// A finding where it is in the view's text now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DiagnosticView {
    pub from: usize,
    pub to: usize,
    pub kind: &'static str,
    pub message: String,
    pub replacements: Vec<String>,
    pub source: String,
    /// The text it is about, without markers.
    pub word: String,
}

/// A segment as it was sent: the core's segment, where it starts in the
/// offsets of the run, and the byte in the core's text at each of its
/// UTF-16 units, one more than it has.
#[derive(Debug)]
struct Sent {
    segment: Segment,
    from: usize,
    bytes: Vec<u32>,
}

#[derive(Debug, Default)]
pub(crate) struct Checks {
    run: Option<(u32, Vec<Sent>)>,
    runs: u32,
    /// The text of each block when its last check came back whole.
    checked: HashMap<BlockId, String>,
}

fn kind_of(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "spelling",
        Severity::Warning => "grammar",
        Severity::Hint => "style",
    }
}

fn severity_of(kind: &str) -> Severity {
    match kind {
        "spelling" => Severity::Error,
        "grammar" => Severity::Warning,
        _ => Severity::Hint,
    }
}

/// The text a checker gets for `segment`, one [`OBJECT`] for each run of
/// skips, and the byte of the segment's text at each UTF-16 unit of it.
fn checked_text(segment: &Segment) -> (String, Vec<u32>) {
    let mut text = String::new();
    let mut bytes = Vec::new();
    let mut skips = segment.skips.iter().peekable();
    for (at, c) in segment.text.char_indices() {
        let at = at as u32;
        while skips.next_if(|skip| skip.end <= at).is_some() {}
        match skips.peek() {
            Some(skip) if skip.start <= at => {
                if skip.start == at {
                    text.push(OBJECT);
                    bytes.push(at);
                }
            }
            _ => {
                text.push(c);
                bytes.extend(std::iter::repeat_n(at, c.len_utf16()));
            }
        }
    }
    bytes.push(segment.text.len() as u32);
    (text, bytes)
}

impl Session {
    /// Start a check of the blocks whose prose changed since their last
    /// whole check. It takes the place of a check still running.
    pub fn check_segments(&mut self) -> CheckRun {
        let segments = self.editor.segments(&self.unchecked_links);
        let checks = &mut self.checks;
        checks.checked.retain(|block, _| segments.iter().any(|segment| &segment.block == block));
        let mut from = 0;
        let mut sent = Vec::new();
        for segment in segments {
            if checks.checked.get(&segment.block) == Some(&segment.text) {
                continue;
            }
            let (text, bytes) = checked_text(&segment);
            let length = bytes.len() - 1;
            sent.push((Sent { segment, from, bytes }, text));
            from += length + 1;
        }
        checks.runs += 1;
        let run = checks.runs;
        let segments = sent
            .iter()
            .map(|(sent, text)| CheckSegment {
                from: sent.from,
                to: sent.from + sent.bytes.len() - 1,
                text: text.clone(),
            })
            .collect();
        checks.run = Some((run, sent.into_iter().map(|(sent, _)| sent).collect()));
        CheckRun { run, segments }
    }

    /// Take in what the checkers found so far in `run`. Before `done` a
    /// segment takes the findings only once there are some in it. Answers
    /// whether the run is still the current one.
    pub fn set_diagnostics(&mut self, run: u32, findings: Vec<CheckFinding>, done: bool) -> bool {
        let Some((current, sent)) = self.checks.run.take() else { return false };
        if current != run {
            self.checks.run = Some((current, sent));
            return false;
        }
        let mut found: Vec<Vec<Finding>> = sent.iter().map(|_| Vec::new()).collect();
        for finding in findings {
            let index = sent.partition_point(|sent| sent.from + sent.bytes.len() - 1 < finding.to);
            let Some(into) = sent.get(index) else { continue };
            if finding.from < into.from || finding.to <= finding.from {
                continue;
            }
            let byte = |at: usize| into.bytes[at - into.from];
            found[index].push(Finding {
                range: byte(finding.from)..byte(finding.to),
                severity: severity_of(&finding.kind),
                message: finding.message,
                fixes: finding.replacements,
                source: finding.source,
            });
        }
        for (sent, findings) in sent.iter().zip(found) {
            if done || !findings.is_empty() {
                self.editor.set_diagnostics(&sent.segment, findings);
            }
            if done {
                self.checks.checked.insert(sent.segment.block.clone(), sent.segment.text.clone());
            }
        }
        if !done {
            self.checks.run = Some((current, sent));
        }
        true
    }

    /// Check every block again with the next check, as when the languages
    /// or the dictionary changed. What is underlined stays until then.
    pub fn forget_checked(&mut self) {
        self.checks.checked.clear();
    }

    /// The findings with where they are in the view's text.
    fn placed(&self) -> Vec<(Range<usize>, Diagnostic)> {
        self.editor
            .diagnostics()
            .into_iter()
            .filter_map(|found| {
                let from = self.place_of(&found.block, found.range.start, Affinity::After)?;
                let to = self.place_of(&found.block, found.range.end, Affinity::Before)?;
                Some((from..to, found))
            })
            .collect()
    }

    /// The underlines that touch `from..to` of the view's text.
    pub(crate) fn diagnostic_looks(&self, from: usize, to: usize) -> Vec<DecorationView> {
        self.placed()
            .into_iter()
            .filter(|(range, _)| range.start < range.end && range.start <= to && from <= range.end)
            .map(|(range, found)| DecorationView {
                from: range.start,
                to: range.end,
                look: "diagnostic",
                value: Some(kind_of(found.severity).to_owned()),
                attrs: None,
            })
            .collect()
    }

    /// The finding at `at` in the view's text.
    pub fn diagnostic_at(&self, at: usize) -> Option<DiagnosticView> {
        let (range, found) =
            self.placed().into_iter().find(|(range, _)| range.start <= at && at <= range.end)?;
        let word = self.editor.doc().inline(&found.block)?.slice(found.range.clone()).plain_text();
        Some(DiagnosticView {
            from: range.start,
            to: range.end,
            kind: kind_of(found.severity),
            message: found.message,
            replacements: found.fixes,
            source: found.source,
            word,
        })
    }

    /// Put `replacement` in place of the finding at `from..to` of the
    /// view's text, as one undo step. Nothing while read-only, or when no
    /// finding is there any more.
    pub fn apply_fix(&mut self, from: usize, to: usize, replacement: &str) -> Result<ViewUpdate, String> {
        if self.read_only {
            return Ok(self.unchanged());
        }
        let Some((_, found)) = self.placed().into_iter().find(|(range, _)| *range == (from..to)) else {
            return Ok(self.unchanged());
        };
        let done = self.editor.apply_fix(&found, replacement).map(drop);
        self.finish(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(from: usize, to: usize, kind: &str) -> CheckFinding {
        CheckFinding {
            from,
            to,
            kind: kind.to_owned(),
            message: "found".to_owned(),
            replacements: vec!["the".to_owned()],
            source: "test".to_owned(),
        }
    }

    /// Flag every `teh` of a run, as a spell checker would.
    fn speller(run: &CheckRun) -> Vec<CheckFinding> {
        run.segments
            .iter()
            .flat_map(|segment| {
                let units: Vec<u16> = segment.text.encode_utf16().collect();
                let teh: Vec<u16> = "teh".encode_utf16().collect();
                let at: Vec<usize> = (0..units.len()).filter(|at| units[*at..].starts_with(&teh)).collect();
                at.into_iter().map(|at| finding(segment.from + at, segment.from + at + 3, "spelling"))
            })
            .collect()
    }

    fn underlined(session: &Session) -> Vec<String> {
        let text: Vec<u16> = session.text().encode_utf16().collect();
        session
            .diagnostic_looks(0, text.len())
            .iter()
            .map(|look| {
                format!(
                    "{} {}",
                    String::from_utf16_lossy(&text[look.from..look.to]),
                    look.value.as_deref().unwrap()
                )
            })
            .collect()
    }

    fn check(session: &mut Session) -> Vec<String> {
        let run = session.check_segments();
        let found = speller(&run);
        assert!(session.set_diagnostics(run.run, found, true));
        underlined(session)
    }

    #[test]
    fn a_segment_has_one_object_for_each_run_that_is_not_prose() {
        let mut session = Session::open("😀 see `a b` [[Note]] and [x](app://n) teh\n\nnext")
            .with_unchecked_links(vec!["app://".to_owned()]);
        let run = session.check_segments();
        let texts: Vec<_> =
            run.segments.iter().map(|segment| (segment.from, segment.to, segment.text.as_str())).collect();
        assert_eq!(texts, [(0, 20, "😀 see \u{fffc} \u{fffc} and \u{fffc} teh"), (21, 25, "next")]);
        assert!(session.set_diagnostics(run.run, speller(&run), true));
        assert_eq!(underlined(&session), ["teh spelling"]);
        // A finding over what is not prose is dropped.
        let run = session.check_segments();
        assert!(run.segments.is_empty());
        session.forget_checked();
        let run = session.check_segments();
        assert!(session.set_diagnostics(
            run.run,
            vec![finding(5, 8, "grammar"), finding(21, 25, "style")],
            true
        ));
        assert_eq!(underlined(&session), ["next style"]);
    }

    #[test]
    fn only_changed_blocks_are_checked_again() {
        let mut session = Session::open("a teh\n\nb teh");
        assert_eq!(check(&mut session), ["teh spelling", "teh spelling"]);
        assert!(session.check_segments().segments.is_empty());
        // Typing in front of the second word moves its underline along.
        session.input(6, 6, "so ", 9, 9).unwrap();
        assert_eq!(underlined(&session), ["teh spelling", "teh spelling"]);
        let run = session.check_segments();
        let texts: Vec<_> = run.segments.iter().map(|segment| segment.text.as_str()).collect();
        assert_eq!(texts, ["so b teh"]);
        session.forget_checked();
        assert_eq!(session.check_segments().segments.len(), 2);
    }

    #[test]
    fn a_newer_check_takes_the_place_of_one_still_running() {
        let mut session = Session::open("a teh b");
        let old = session.check_segments();
        let new = session.check_segments();
        assert!(!session.set_diagnostics(old.run, speller(&old), true));
        assert!(underlined(&session).is_empty());
        // Parts come in as checkers finish, and a block is checked once the
        // whole answer is in.
        assert!(session.set_diagnostics(new.run, vec![finding(2, 5, "grammar")], false));
        assert_eq!(underlined(&session), ["teh grammar"]);
        assert!(session.set_diagnostics(new.run, vec![], false));
        assert_eq!(underlined(&session), ["teh grammar"], "a part without findings in a segment leaves it");
        assert_eq!(session.check_segments().segments.len(), 1, "not checked until done");
        let run = session.check_segments();
        assert!(session.set_diagnostics(run.run, vec![], true));
        assert!(underlined(&session).is_empty());
        assert!(!session.set_diagnostics(run.run, vec![], true), "a run that is done takes nothing more");
    }

    #[test]
    fn a_late_answer_lands_where_its_text_is_now() {
        let mut session = Session::open("a teh b");
        let run = session.check_segments();
        session.input(0, 0, "so ", 3, 3).unwrap();
        assert!(session.set_diagnostics(run.run, speller(&run), true));
        assert_eq!(underlined(&session), ["teh spelling"]);
        assert_eq!(session.diagnostic_at(6).unwrap().from, 5);
        // The changed block is checked again.
        assert_eq!(session.check_segments().segments[0].text, "so a teh b");
    }

    #[test]
    fn a_fix_is_one_undo_step_and_refused_while_read_only() {
        let mut session = Session::open("a **teh** b");
        check(&mut session);
        let found = session.diagnostic_at(5).unwrap();
        assert_eq!((found.kind, found.word.as_str(), found.source.as_str()), ("spelling", "teh", "test"));
        session.set_read_only(true);
        assert!(session.apply_fix(found.from, found.to, "the").unwrap().changes.is_empty());
        session.set_read_only(false);
        // A finding that is no longer at that place is left alone.
        assert!(session.apply_fix(found.from + 1, found.to, "the").unwrap().changes.is_empty());
        session.apply_fix(found.from, found.to, "tea").unwrap();
        assert_eq!(session.markdown(), "a **tea** b\n");
        assert!(session.diagnostic_at(5).is_none());
        session.command("undo").unwrap();
        assert_eq!(session.markdown(), "a **teh** b\n");
    }
}
