//! Find and replace. The cases follow the search tests of mindstream-notes.

use folio_editor::scenario::{load, show};
use folio_editor::{FindBar, Match, SearchOptions};

const PLAIN: SearchOptions =
    SearchOptions { case_sensitive: false, whole_word: false, regex: false, preserve_case: false };

/// The matches of a query, each as the text it covers.
fn found(document: &str, query: &str, options: &SearchOptions) -> Vec<String> {
    let editor = load(document);
    let matches = editor.find(query, options);
    matches
        .iter()
        .map(|found| editor.doc().inline(&found.block).unwrap().slice(found.range.clone()).plain_text())
        .collect()
}

#[test]
fn matches_are_found_in_the_content() {
    assert!(found("some text", "", &PLAIN).is_empty());
    assert_eq!(found("ab ab\n\nab", "ab", &PLAIN), ["ab", "ab", "ab"]);
    assert_eq!(found("Ab aB", "ab", &PLAIN), ["Ab", "aB"]);
    // Markers are not text, so a word that is half bold is one word.
    assert_eq!(found("wo**rd** and `word`", "word", &PLAIN), ["word", "word"]);
    assert!(found("a **b** c", "*", &PLAIN).is_empty());
    // Not across blocks and not across an atom.
    assert!(found("ab\n\ncd", "bc", &PLAIN).is_empty());
    assert!(found("ab[[N]]cd", "bc", &PLAIN).is_empty());
    assert_eq!(found("# ab\n\n- ab\n\n> ab\n\n```\nab\n```", "ab", &PLAIN).len(), 4);
    // Matches do not overlap.
    assert_eq!(found("aaaa", "aa", &PLAIN), ["aa", "aa"]);
}

#[test]
fn the_options_narrow_the_search() {
    let case = SearchOptions { case_sensitive: true, ..PLAIN };
    assert_eq!(found("Ab ab AB", "ab", &case), ["ab"]);
    let word = SearchOptions { whole_word: true, ..PLAIN };
    assert_eq!(found("cat concat cat.", "cat", &word), ["cat", "cat"]);
    let regex = SearchOptions { regex: true, ..PLAIN };
    assert_eq!(found("a1 b22 c", r"[a-z]\d+", &regex), ["a1", "b22"]);
    assert!(found("abc", "(", &regex).is_empty(), "an invalid pattern matches nothing");
    assert!(found("abc", "x*", &regex).is_empty(), "a pattern that matches nothing is no match");
    assert_eq!(found("a.c abc", "a.c", &PLAIN), ["a.c"], "without the option a dot is a dot");
}

#[test]
fn a_match_is_selected_and_replaced() {
    let mut editor = load("one |two three two");
    let matches = editor.find("two", &PLAIN);
    editor.select_match(&matches[1]).unwrap();
    assert_eq!(show(&editor), "one two three «two|\n");
    editor.replace_match(&matches[1], "two", "2", &PLAIN).unwrap();
    assert_eq!(show(&editor), "one two three 2|\n");
    assert!(editor.undo());
    assert_eq!(show(&editor), "one two three «two|\n");
}

#[test]
fn replace_all_is_one_step() {
    let mut editor = load("|cat and **cat**\n\n- a cat\n\n```\ncat\n```");
    assert_eq!(editor.replace_all("cat", "tiger", &PLAIN).unwrap(), 4);
    // The replacement takes the marks of what it replaces.
    assert_eq!(show(&editor), "tiger and **tiger**\n\n- a tiger\n\n```\ntiger|\n```\n");
    assert!(editor.undo());
    assert_eq!(show(&editor), "|cat and **cat**\n\n- a cat\n\n```\ncat\n```\n");
    assert_eq!(editor.replace_all("dog", "x", &PLAIN).unwrap(), 0);
}

#[test]
fn a_replacement_can_keep_the_case_and_use_groups() {
    let keep = SearchOptions { preserve_case: true, ..PLAIN };
    let mut editor = load("|cat CAT Cat cAt");
    editor.replace_all("cat", "dog", &keep).unwrap();
    assert_eq!(show(&editor), "dog DOG Dog dog|\n");

    let regex = SearchOptions { regex: true, ..PLAIN };
    let mut editor = load("|2024-05-01 and 2025-12-31");
    editor.replace_all(r"(\d+)-(\d+)-(\d+)", "$3.$2.$1", &regex).unwrap();
    assert_eq!(show(&editor), "01.05.2024 and 31.12.2025|\n");
}

#[test]
fn a_match_names_its_block() {
    let editor = load("a\n\nb a");
    let matches: Vec<Match> = editor.find("a", &PLAIN);
    assert_eq!(matches.len(), 2);
    assert_ne!(matches[0].block, matches[1].block);
    assert_eq!((matches[0].range.clone(), matches[1].range.clone()), (0..1, 2..3));
}

#[test]
fn the_find_bar_walks_and_replaces() {
    let mut editor = load("a x b |x c x");
    let mut bar = FindBar::new("x", &editor);
    assert_eq!((bar.matches().len(), bar.current()), (3, Some(1)), "the first match behind the caret");
    bar.step(&mut editor, true).unwrap();
    assert_eq!(show(&editor), "a x b «x| c x\n");
    bar.step(&mut editor, true).unwrap();
    bar.step(&mut editor, true).unwrap();
    assert_eq!(show(&editor), "a «x| b x c x\n", "around the end to the first");
    bar.step(&mut editor, false).unwrap();
    assert_eq!(show(&editor), "a x b x c «x|\n");

    bar.in_replacement = true;
    bar.insert("yy", &editor);
    bar.replace(&mut editor).unwrap();
    assert_eq!(show(&editor), "a «x| b x c yy\n", "replaced, and on to the next");
    assert_eq!(bar.replace_all(&mut editor).unwrap(), 2);
    assert_eq!(show(&editor), "a yy b yy| c yy\n");
    assert_eq!(bar.matches().len(), 0);

    bar.in_replacement = false;
    bar.backspace(&editor);
    bar.insert("y", &editor);
    assert_eq!(bar.matches().len(), 6);
}
