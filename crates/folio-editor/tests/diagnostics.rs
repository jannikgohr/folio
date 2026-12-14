//! Diagnostics. The cases follow the diagnostics tests of mindstream-notes
//! where they carry over.

use folio_editor::scenario::{load, show};
use folio_editor::{ATOM, Editor, Finding, Segment, Severity};

fn finding(range: std::ops::Range<u32>, fix: &str) -> Finding {
    Finding {
        range,
        severity: Severity::Warning,
        message: "misspelled".to_owned(),
        fixes: vec![fix.to_owned()],
        source: "speller".to_owned(),
    }
}

/// Flag every `teh` in a segment, the way a spell checker would.
fn check(segment: &Segment) -> Vec<Finding> {
    segment.text.match_indices("teh").map(|(at, _)| finding(at as u32..at as u32 + 3, "the")).collect()
}

fn check_all(editor: &mut Editor) {
    for segment in editor.segments(&[]) {
        let findings = check(&segment);
        editor.set_diagnostics(&segment, findings);
    }
}

/// The text each diagnostic covers right now.
fn flagged(editor: &Editor) -> Vec<String> {
    editor
        .diagnostics()
        .iter()
        .map(|found| editor.doc().inline(&found.block).unwrap().slice(found.range.clone()).plain_text())
        .collect()
}

#[test]
fn the_document_is_cut_into_blocks_of_prose() {
    let editor = load("# Title\n\nfirst **bold**\n\n- item\n\n```\ncode\n```\n\n<br>\n\n> quote");
    let texts: Vec<String> = editor.segments(&[]).into_iter().map(|segment| segment.text).collect();
    // Headings count, code blocks and empty blocks do not.
    assert_eq!(texts, ["Title", "first bold", "item", "quote"]);
}

#[test]
fn code_and_atoms_are_not_prose() {
    let editor = load("see `teh code` and [[Teh Note]] or @teh, [a teh link](https://x.y)");
    let segment = &editor.segments(&[])[0];
    assert_eq!(segment.text, format!("see teh code and {ATOM} or {ATOM}, a teh link"));
    assert_eq!(segment.skips, [4..12, 17..18, 22..23]);
    // The text of an ordinary link is prose and is checked.
    let mut editor = editor;
    check_all(&mut editor);
    assert_eq!(flagged(&editor), ["teh"]);
    assert_eq!(editor.diagnostics()[0].range, 27..30);
    assert!(load("[[Only a link]]").segments(&[]).is_empty());
    assert!(load("`only code`").segments(&[]).is_empty());
}

#[test]
fn links_to_unchecked_addresses_are_not_prose() {
    let editor = load("a [teh note](app://note/1) and [teh web](https://x.y)");
    let unchecked = ["app://".to_owned()];
    let segment = &editor.segments(&unchecked)[0];
    assert_eq!(segment.text, "a teh note and teh web");
    let note = 2..10;
    assert_eq!(segment.skips, std::slice::from_ref(&note));
    assert_eq!(editor.segment(&segment.block, &unchecked).unwrap().skips, std::slice::from_ref(&note));
    assert!(load("[only](app://x)").segments(&unchecked).is_empty());
}

#[test]
fn findings_that_fit_nowhere_are_dropped() {
    let mut editor = load("abc");
    let segment = editor.segments(&[]).remove(0);
    let odd = vec![finding(1..9, "x"), finding(2..2, "x"), finding(0..1, "x")];
    editor.set_diagnostics(&segment, odd);
    assert_eq!(flagged(&editor), ["a"]);
    // New findings for a block take the place of the old ones.
    editor.set_diagnostics(&segment, vec![finding(1..2, "x")]);
    assert_eq!(flagged(&editor), ["b"]);
    editor.clear_diagnostics();
    assert!(editor.diagnostics().is_empty());
}

#[test]
fn a_finding_follows_its_text() {
    let mut editor = load("|see teh cat\n\nand teh dog");
    check_all(&mut editor);
    assert_eq!(flagged(&editor), ["teh", "teh"]);
    // An edit in front of the word moves the finding with it.
    editor.insert("Well, ").unwrap();
    assert_eq!(flagged(&editor), ["teh", "teh"]);
    assert_eq!(editor.diagnostics()[0].range, 10..13);
    // Text that moves to another block is new text there, so its finding
    // goes. The host checks the changed blocks again.
    editor.move_word(true, false).unwrap();
    editor.enter().unwrap();
    assert_eq!(flagged(&editor), ["teh"]);
    assert_eq!(editor.segments(&[]).len(), 3);
    // Deleting the word drops it.
    let mut editor = load("see teh| cat");
    check_all(&mut editor);
    editor.delete_word(false).unwrap();
    assert_eq!(flagged(&editor), Vec::<String>::new());
}

#[test]
fn a_fix_replaces_the_flagged_text_only() {
    let mut editor = load("|see **teh** cat teh end");
    check_all(&mut editor);
    editor.insert("Now ").unwrap();
    let second = editor.diagnostics().remove(1);
    assert_eq!(second.source, "speller");
    assert!(editor.apply_fix(&second, "the").unwrap());
    assert_eq!(show(&editor), "Now see **teh** cat the| end\n");
    assert_eq!(flagged(&editor), ["teh"], "the other finding stays");
    // The fix keeps the marks of the text it replaces, and undo takes it
    // back.
    let first = editor.diagnostics().remove(0);
    // A fix need not be among the finding's own.
    assert!(editor.apply_fix(&first, "tea").unwrap());
    assert_eq!(show(&editor), "Now see **tea**| cat the end\n");
    assert!(editor.diagnostics().is_empty());
    assert!(editor.undo());
    assert_eq!(show(&editor), "Now see **teh** cat the| end\n");
    // A finding that is gone does nothing.
    assert!(!editor.apply_fix(&first, "the").unwrap());
}

#[test]
fn a_late_result_lands_where_the_text_is_now() {
    let mut editor = load("|a teh b");
    let checked = editor.segments(&[]).remove(0);
    let findings = check(&checked);
    // The user typed on while the checker was busy.
    editor.insert("so ").unwrap();
    editor.set_diagnostics(&checked, findings.clone());
    assert_eq!(flagged(&editor), ["teh"]);
    assert_eq!(editor.diagnostics()[0].range, 5..8);
    // A result for text that was changed in the meantime is dropped.
    let mut editor = load("a teh| b");
    let checked = editor.segments(&[]).remove(0);
    editor.backspace().unwrap();
    editor.set_diagnostics(&checked, findings);
    assert!(editor.diagnostics().is_empty());
}

#[test]
fn the_caret_finds_its_diagnostic() {
    let mut editor = load("a te|h b");
    check_all(&mut editor);
    assert_eq!(editor.diagnostic_at_caret().unwrap().message, "misspelled");
    editor.move_word(true, false).unwrap();
    editor.move_word(true, false).unwrap();
    assert!(editor.diagnostic_at_caret().is_none());
}
