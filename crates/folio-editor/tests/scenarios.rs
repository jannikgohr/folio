//! Each command at the start, middle and end of a block, and across
//! blocks. A scenario is a Markdown document with `|` for the caret and
//! `«` for the anchor of a selection.

use folio_editor::scenario::{load, show};
use folio_editor::{Editor, Tool};
use folio_markdown::attr;
use folio_model::{Attrs, kind, mark};

#[derive(Clone, Copy, Debug)]
enum Key {
    Type(&'static str),
    Enter,
    ShiftEnter,
    CtrlEnter,
    CtrlShiftEnter,
    OpenStart,
    Backspace,
    Delete,
    Tab,
    ShiftTab,
    Up,
    Down,
    Bold,
    Italic,
    Code,
    Undo,
    Redo,
    WordLeft,
    WordRight,
    SelectWordRight,
    DeleteWordLeft,
    Paste(&'static str),
    Cut,
    SelectAll,
    /// One of the actions the table menus offer at the caret.
    Table(usize),
}
use Key::*;

fn press(editor: &mut Editor, key: Key) {
    match key {
        Type(text) => {
            // One call per character, the way keys arrive.
            let mut buffer = [0; 4];
            for c in text.chars() {
                editor.insert(c.encode_utf8(&mut buffer)).unwrap();
            }
        }
        Enter => editor.enter().unwrap(),
        ShiftEnter => editor.line_break().unwrap(),
        CtrlEnter => editor.exit_block().unwrap(),
        CtrlShiftEnter => editor.open_above().unwrap(),
        OpenStart => editor.open_start().unwrap(),
        Backspace => editor.backspace().unwrap(),
        Delete => editor.delete().unwrap(),
        Tab => editor.indent().unwrap(),
        ShiftTab => editor.outdent().unwrap(),
        Up => editor.move_up().unwrap(),
        Down => editor.move_down().unwrap(),
        Bold => drop(editor.toggle_mark(mark::STRONG).unwrap()),
        Italic => drop(editor.toggle_mark(mark::EM).unwrap()),
        Code => drop(editor.toggle_mark(mark::CODE).unwrap()),
        WordLeft => editor.move_word(false, false).unwrap(),
        WordRight => editor.move_word(true, false).unwrap(),
        SelectWordRight => editor.move_word(true, true).unwrap(),
        DeleteWordLeft => editor.delete_word(false).unwrap(),
        Paste(text) => editor.paste(text).unwrap(),
        Cut => {
            // What a cut puts on the clipboard comes back with a paste.
            let text = editor.selected_markdown();
            editor.delete_selection().unwrap();
            editor.paste(&text).unwrap();
        }
        SelectAll => editor.select_all().unwrap(),
        Table(pick) => {
            let mut actions = editor.table_actions(folio_editor::TableAxis::Row);
            actions.extend(editor.table_actions(folio_editor::TableAxis::Column));
            if !actions.is_empty() {
                editor.table_run(actions[pick % actions.len()]).unwrap();
            }
        }
        Undo => drop(editor.undo()),
        Redo => drop(editor.redo()),
    }
}

/// Run every case: load the first scenario, press the keys, expect the
/// second. Lines of a scenario are joined with `\n`.
fn check(cases: &[(&str, &[Key], &str)]) {
    for (before, keys, after) in cases {
        let mut editor = load(before);
        assert_eq!(show(&editor).trim_end(), *before, "the scenario reads back");
        for key in *keys {
            press(&mut editor, *key);
        }
        assert_eq!(show(&editor).trim_end(), *after, "{before:?} then {keys:?}");
        assert!(editor.doc().tree().is_valid(editor.doc().schema()));
    }
}

#[test]
fn enter_splits_blocks() {
    check(&[
        ("ab|", &[Enter], "ab\n\n|"),
        ("a|b", &[Enter], "a\n\n|b"),
        ("|ab", &[Enter], "<br>\n\n|ab"),
        ("a **b|c** d", &[Enter], "a **b**\n\n**|c** d"),
        ("# Title|", &[Enter], "# Title\n\n|"),
        ("# Ti|tle", &[Enter], "# Ti\n\n|tle"),
        ("- a|", &[Enter], "- a\n- |"),
        ("- a|b", &[Enter], "- a\n- |b"),
        ("1. a|", &[Enter], "1. a\n2. |"),
        ("- [x] a|", &[Enter], "- [x] a\n- [ ] |"),
        ("a«bc|d", &[Enter], "a\n\n|d"),
        ("a«b\n\nc|d", &[Enter], "a\n\n|d"),
        ("```\na|b\n```", &[Enter], "```\na\n|b\n```"),
    ]);
}

#[test]
fn shift_enter_breaks_the_line_where_the_block_can_hold_a_break() {
    check(&[
        ("a|b", &[ShiftEnter], "a\n|b"),
        ("> [!tip]|", &[ShiftEnter, Type("x")], "> [!tip]\n> x|"),
        ("- a|b", &[ShiftEnter], "- a\n  |b"),
        ("```\na|b\n```", &[ShiftEnter], "```\na\n|b\n```"),
        // A heading holds one line.
        ("# Ti|tle", &[ShiftEnter], "# Ti\n\n|tle"),
        // A selection across blocks goes first, so the block that stays decides.
        ("# a«b\n\nc|d", &[ShiftEnter], "# a\n\n|d"),
        ("a«b\n\n# c|d", &[ShiftEnter], "a\n|d"),
    ]);
}

#[test]
fn there_are_ways_out_of_a_code_block() {
    check(&[
        ("```\na|b\n```", &[CtrlEnter], "```\nab\n```\n\n|"),
        // Enter three times at the end. The empty lines go.
        ("```\nab|\n```", &[Enter, Enter, Enter], "```\nab\n```\n\n|"),
        ("```\nab|\n```", &[Enter, Enter], "```\nab\n\n|\n```"),
        // Empty lines in the middle are code.
        ("```\na|b\n```", &[Enter, Enter, Enter], "```\na\n\n\n|b\n```"),
        ("```\n|\n```", &[Backspace], "|"),
        ("- a|\n- b", &[CtrlEnter], "- a\n\n|\n\n- b"),
        // At the end of a quote it leaves the quote, elsewhere it stays in.
        ("> a\n>\n> b|", &[CtrlEnter], "> a\n>\n> b\n\n|"),
        ("> a|\n>\n> b", &[CtrlEnter], "> a\n>\n> |\n>\n> b"),
        ("> b|c", &[CtrlEnter], "> bc\n>\n> |"),
        ("> a|", &[Type("b"), CtrlEnter], "> ab\n\n|"),
        ("> ```\n> a|\n> ```", &[CtrlEnter], "> ```\n> a\n> ```\n>\n> |"),
        ("> - a|", &[CtrlEnter], "> - a\n>\n> |"),
        ("> a\n>\n> # b|", &[CtrlEnter], "> a\n>\n> # b\n\n|"),
        // And a way in front of one.
        ("```\na|b\n```", &[CtrlShiftEnter], "|\n\n```\nab\n```"),
        ("```\na|b\n```", &[CtrlShiftEnter, Undo], "```\na|b\n```"),
        ("a\n\n# b|", &[CtrlShiftEnter, Type("x")], "a\n\nx|\n\n# b"),
        // On the first line of a quote it goes in front of the quote, so a
        // callout keeps its marker. Further down it stays in.
        ("> |[!warning] Warning\n> tihi", &[CtrlShiftEnter, Type("X")], "X|\n\n> [!warning] Warning\n> tihi"),
        ("> |Plain quote", &[CtrlShiftEnter, Type("X")], "X|\n\n> Plain quote"),
        ("> Pla|in quote", &[CtrlShiftEnter], "|\n\n> Plain quote"),
        ("> - a|", &[CtrlShiftEnter], "|\n\n> - a"),
        ("> a\n>\n> |b", &[CtrlShiftEnter], "> a\n>\n> |\n>\n> b"),
        // It leaves every quote whose first line it is on, but no list item.
        ("> > |a", &[CtrlShiftEnter], "|\n\n> > a"),
        ("> a\n>\n> > |b", &[CtrlShiftEnter], "> a\n>\n> |\n>\n> > b"),
        ("- a\n\n  > |b", &[CtrlShiftEnter], "- a\n\n  |\n\n  > b"),
    ]);
}

/// What a host runs to get from a title into the note: a line at the
/// start that is a paragraph of its own.
#[test]
fn open_start_puts_the_caret_in_a_paragraph_at_the_start() {
    check(&[
        ("> [!note] Note\n> a|", &[OpenStart], "|\n\n> [!note] Note\n> a"),
        ("> a|", &[OpenStart], "|\n\n> a"),
        ("- a\n- b|", &[OpenStart], "|\n\n- a\n- b"),
        ("```\na|\n```", &[OpenStart], "|\n\n```\na\n```"),
        ("| a | b‸ |\n| --- | --- |", &[OpenStart], "‸\n\n| a | b |\n| --- | --- |"),
        ("# a|", &[OpenStart], "|\n\n# a"),
        ("ab\n\nc|", &[OpenStart], "|ab\n\nc"),
        ("|\n\n- a", &[OpenStart], "|\n\n- a"),
        ("<br>\n\n- a|", &[OpenStart], "|\n\n- a"),
        // A second time it adds nothing.
        ("- a|", &[OpenStart, OpenStart], "|\n\n- a"),
        ("ab|", &[OpenStart, OpenStart], "|ab"),
        // The new line is one undo step.
        ("- a|", &[OpenStart, Type("x")], "x|\n\n- a"),
        ("- a|", &[OpenStart, Undo], "- a|"),
    ]);
}

#[test]
fn enter_keeps_children_below_their_item() {
    check(&[
        // Behind an item with children the new item is the first child.
        ("- a|\n  - b", &[Enter], "- a\n  - |\n  - b"),
        // In the middle the first half goes in front.
        ("- a|c\n  - b", &[Enter], "- a\n- |c\n  - b"),
    ]);
}

#[test]
fn enter_on_an_empty_block_steps_out() {
    check(&[
        ("- a\n- |", &[Enter], "- a\n\n|"),
        ("- a\n  - |", &[Enter], "- a\n- |"),
        ("> a\n>\n> |", &[Enter], "> a\n\n|"),
        ("- a\n- |", &[Enter, Enter], "- a\n\n<br>\n\n|"),
    ]);
}

#[test]
fn backspace_at_the_start_of_a_block() {
    check(&[
        ("a\n\n|b", &[Backspace], "a|b"),
        ("**a**\n\n|b", &[Backspace], "**a**|b"),
        ("a\n\n|", &[Backspace], "a|"),
        ("# |a", &[Backspace], "|a"),
        ("- |a", &[Backspace], "|a"),
        ("- a\n  - |b", &[Backspace], "- a\n- |b"),
        ("- a\n  - |b", &[Backspace, Backspace], "- a\n\n|b"),
        ("- a\n  - |b", &[Backspace, Backspace, Backspace], "- a|b"),
        ("> |a\n>\n> b", &[Backspace], "|a\n\n> b"),
        ("> |a", &[Backspace], "|a"),
        ("a\n\n---\n\n|b", &[Backspace], "a\n\n|b"),
        ("```\nx\n```\n\n|", &[Backspace], "```\nx|\n```"),
        ("- a\n\n  |b", &[Backspace], "- a|b"),
        ("|a", &[Backspace], "|a"),
        ("ab|", &[Backspace], "a|"),
        ("a«bc|d", &[Backspace], "a|d"),
        ("a«b\n\n# c\n\n- d|e", &[Backspace], "a|e"),
    ]);
}

#[test]
fn delete_at_the_end_of_a_block() {
    check(&[
        ("a|\n\nb", &[Delete], "a|b"),
        ("a|\n\n# b", &[Delete], "a|b"),
        ("- a|\n  - b\n    - c", &[Delete], "- a|b\n  - c"),
        ("a|\n\n---\n\nb", &[Delete], "a|\n\nb"),
        ("|ab", &[Delete], "|b"),
        ("a|", &[Delete], "a|"),
        ("a|b«", &[Delete], "a|"),
    ]);
}

#[test]
fn a_selection_across_blocks_keeps_what_lies_behind_it() {
    check(&[
        // The child of a deleted item moves up to where the item was.
        ("- a«b\n- c|d\n  - e", &[Backspace], "- a|d\n- e"),
        ("a|b\n\n- c\n  - d«e\n    - f", &[Delete], "a|e\n\n- f"),
        ("a«b\n\nc|d", &[Type("x")], "ax|d"),
    ]);
}

#[test]
fn tab_moves_items_in_and_out() {
    check(&[
        ("- a\n- b|", &[Tab], "- a\n  - b|"),
        ("- a|", &[Tab], "- a|"),
        ("a\n\nb|", &[Tab], "a\n\nb|"),
        ("- a\n  - b|", &[ShiftTab], "- a\n- b|"),
        // The items below come along, so no line moves on the screen.
        ("- a\n  - |b\n  - c", &[ShiftTab], "- a\n- |b\n  - c"),
        ("- a|", &[ShiftTab], "- a|"),
        ("- a\n- b|\n- c", &[Up], "- b|\n- a\n- c"),
        ("- a\n- b|\n- c", &[Down], "- a\n- c\n- b|"),
        ("- a|", &[Up, Down], "- a|"),
    ]);
}

#[test]
fn markdown_at_the_start_of_a_block_changes_the_block() {
    check(&[
        ("|", &[Type("# a")], "# a|"),
        ("|", &[Type("### a")], "### a|"),
        ("|rest", &[Type("# ")], "# |rest"),
        ("|", &[Type("- a")], "- a|"),
        ("|", &[Type("* a")], "- a|"),
        ("|", &[Type("1. a")], "1. a|"),
        ("|", &[Type("7) a")], "7. a|"),
        ("|", &[Type("> a")], "> a|"),
        ("|", &[Type("- [ ] a")], "- [ ] a|"),
        ("|", &[Type("- [x] a")], "- [x] a|"),
        ("|", &[Type("```rust"), Enter, Type("x")], "```rust\nx|\n```"),
        ("|", &[Type("---"), Enter], "---\n\n|"),
        // A divider from its third mark on, whose line edits as text.
        ("a\n\n|", &[Type("***"), Enter, Type("b")], "a\n\n---\n\nb|"),
        ("|", &[Type("---x")], "---x|"),
        ("|", &[Type("---"), Backspace], "--|"),
        // Text that starts with backticks is no fence.
        ("|some text", &[Type("```"), Enter], "\\```\n\n|some text"),
        // Only at the start, and only in a paragraph.
        ("a|", &[Type(" # b")], "a # b|"),
        ("# |", &[Type("- a")], "# - a|"),
        // One undo brings the typed characters back as text.
        ("|", &[Type("# "), Undo], "\\# |"),
    ]);
}

#[test]
fn marks_toggle_over_the_selection() {
    check(&[
        ("a «b| c", &[Bold], "a **«b|** c"),
        ("a **«b|** c", &[Bold], "a «b| c"),
        ("a «b **c**| d", &[Bold], "a **«b c|** d"),
        ("«a b|", &[Italic], "*«a b|*"),
        // Blanks at the ends stay unmarked, so no tag is needed.
        ("a« b |c", &[Bold], "a« **b** |c"),
        ("«a\n\nb|", &[Bold], "**«a**\n\n**b|**"),
        ("«a\n\n```\nx\n```\n\nb|", &[Code], "`«a`\n\n```\nx\n```\n\n`b|`"),
        ("|a«", &[Bold], "**|a«**"),
    ]);
}

#[test]
fn a_mark_at_a_caret_is_a_pair_of_markers() {
    check(&[
        ("a |", &[Bold, Type("b")], "a **b|**"),
        ("a |", &[Bold, Bold], "a |"),
        ("a |", &[Code, Type("x")], "a `x|`"),
        // A blank right behind the opening marker would keep it from
        // opening, so the blank goes in front of the pair.
        ("a|", &[Italic, Type(" b")], "a *b|*"),
        ("a|", &[Bold, Type("  b")], "a  **b|**"),
        ("**a**| c", &[Italic, Type(" b")], "**a** *b|* c"),
        // Inside bold text the key does nothing.
        ("**a|b**", &[Bold], "**a|b**"),
        ("```\n|\n```", &[Bold], "```\n|\n```"),
    ]);
}

#[test]
fn a_character_is_what_a_person_sees_as_one() {
    // A thumbs up with a skin tone, a family joined by zero width joiners,
    // an `e` with a combining accent and a flag.
    for cluster in ["👍🏽", "👨‍👩‍👧", "e\u{301}", "🇩🇪"] {
        let before = format!("a{cluster}|b");
        let moved = format!("a|{cluster}b");
        check(&[(&before, &[Backspace], "a|b"), (&moved, &[Delete], "a|b")]);
        let mut editor = load(&before);
        editor.move_caret(false, false).unwrap();
        assert_eq!(show(&editor).trim_end(), moved, "one step back over {cluster:?}");
        editor.move_caret(true, false).unwrap();
        assert_eq!(show(&editor).trim_end(), before);
    }
}

/// Ported from the link boundary tests of mindstream-notes. There the
/// editor had to track whether the caret at the edge of a link was inside
/// or outside. Here the markers say it.
#[test]
fn typing_at_the_edge_of_a_link() {
    // The buffer with `|` at the caret. Both sides of a closing bracket
    // are the same place in the content, so a scenario cannot tell them
    // apart.
    let cases = [
        // Inside the brackets the text of the link grows, by one character
        // or by many.
        ("[note|](https://a.b)", "s", "[notes|](https://a.b)"),
        ("[note|](https://a.b)", " two", "[note two|](https://a.b)"),
        ("[|note](https://a.b)", "a ", "[a |note](https://a.b)"),
        // Outside of them it does not.
        ("[note](https://a.b)|", "s", "[note](https://a.b)s|"),
        ("|[note](https://a.b)", "a", "a|[note](https://a.b)"),
        ("[**note**](https://a.b)|", "s", "[**note**](https://a.b)s|"),
        ("[**note|**](https://a.b)", "s", "[**notes|**](https://a.b)"),
        // A wikilink is one unit with its target inside.
        ("[[Note]]|", "s", "[[Note]]s|"),
        ("|[[Note]]", "a", "a|[[Note]]"),
    ];
    for (before, typed, after) in cases {
        let caret = before.find('|').unwrap();
        let mut editor = load(&format!("|{}", before.replace('|', "")));
        editor.set_selection(folio_editor::BufferSelection::caret(caret)).unwrap();
        press(&mut editor, Type(typed));
        let buffer = editor.buffer().unwrap();
        let mut text = buffer.text().to_owned();
        text.insert(buffer.selection().head, '|');
        assert_eq!(text, after, "{typed:?} typed in {before:?}");
        // The document holds what the buffer shows.
        assert_eq!(show(&editor).trim_end().replace('|', ""), after.replace('|', ""));
    }
}

/// Ported from the auto-pair tests of mindstream-notes.
#[test]
fn brackets_come_in_pairs() {
    check(&[
        ("|", &[Type("(")], "(|)"),
        ("|", &[Type("{")], "{|}"),
        // Typing `[` twice builds the start of a wikilink.
        ("|", &[Type("[[")], "[[|]]"),
        // A selection is wrapped and stays selected.
        ("«hello| world", &[Type("(")], "(«hello|) world"),
        // A closing bracket in front of the same one steps over it.
        ("(|)", &[Type(")")], "()|"),
        ("(|]", &[Type(")")], "()|]"),
        ("(|", &[Type(")")], "()|"),
        ("«(|)", &[Type(")")], ")|)"),
        ("|", &[Type("(a)")], "(a)|"),
        // Other input is typed as it is.
        ("|", &[Type("a<")], "a<|"),
        // Code is left alone, prose next to code is not.
        ("```\n|\n```", &[Type("(")], "```\n(|\n```"),
        ("`a|b`", &[Type("(")], "`a(|b`"),
        ("`a` |", &[Type("(")], "`a` (|)"),
        // One key takes an empty pair.
        ("(|)", &[Backspace], "|"),
        ("|()", &[Delete], "|"),
        ("(|]", &[Backspace], "|]"),
        ("()|", &[Backspace], "(|"),
        ("a|", &[Backspace], "|"),
        ("«(|)", &[Backspace], "|)"),
        ("```\n(|)\n```", &[Backspace], "```\n|)\n```"),
        ("(|\n)", &[Backspace], "|\n)"),
        // Undo takes the pair back as one.
        ("a |", &[Type("("), Undo], "a |"),
    ]);
}

#[test]
fn text_typed_behind_a_callout_marker_starts_its_title() {
    check(&[
        ("> [!warning]|", &[Type("Mind")], "> [!warning] Mind|"),
        ("> [!warning]|", &[Type("M"), Undo], "> [!warning]|"),
        ("> [!warning]| Title", &[Type("x")], "> [!warning] x| Title"),
        // A fold sign, a blank and a line break go in as typed.
        ("> [!warning]|", &[Type("-")], "> [!warning]-|"),
        ("> [!warning]-|", &[Type("x")], "> [!warning]- x|"),
        ("> [!warning]|", &[Type(" ")], "> [!warning] |"),
        // Outside a quote's first paragraph the marker is only text.
        ("[!warning]|", &[Type("x")], "[!warning]x|"),
        ("> a\n>\n> [!warning]|", &[Type("x")], "> a\n>\n> [!warning]x|"),
    ]);
    // Without callouts the marker is only text.
    let mut editor = load("> [!warning]|");
    editor.set_callouts(false);
    press(&mut editor, Type("x"));
    assert_eq!(show(&editor).trim_end(), "> [!warning]x|");
}

/// In a document with a table the caret is `‸`, since the pipe is taken.
#[test]
fn keys_move_through_a_table() {
    const TABLE: &str = "| a‸ | b |\n| --- | --- |\n| c | d |";
    check(&[
        (TABLE, &[Tab], "| a | b‸ |\n| --- | --- |\n| c | d |"),
        (TABLE, &[Tab, Tab, Tab], "| a | b |\n| --- | --- |\n| c | d‸ |"),
        (TABLE, &[Tab, Tab, ShiftTab], "| a | b‸ |\n| --- | --- |\n| c | d |"),
        (TABLE, &[ShiftTab], TABLE),
        // Behind the last cell the table grows by a row.
        (TABLE, &[Tab, Tab, Tab, Tab, Type("e")], "| a | b |\n| --- | --- |\n| c | d |\n| e‸ |  |"),
        // Enter goes down the column, and adds a row at the bottom.
        (TABLE, &[Enter], "| a | b |\n| --- | --- |\n| c‸ | d |"),
        (TABLE, &[Enter, Enter, Type("x")], "| a | b |\n| --- | --- |\n| c | d |\n| x‸ |  |"),
        // A cell stays a cell.
        ("| ‸a | b |\n| --- | --- |", &[Backspace], "| ‸a | b |\n| --- | --- |"),
        (TABLE, &[Delete], TABLE),
        (TABLE, &[Up, Down], TABLE),
        (TABLE, &[Type(" **x**")], "| a **x‸** | b |\n| --- | --- |\n| c | d |"),
        (TABLE, &[Paste("two\n\nblocks")], "| atwo blocks‸ | b |\n| --- | --- |\n| c | d |"),
        // Ctrl+Enter leaves the table.
        (TABLE, &[CtrlEnter, Type("x")], "| a | b |\n| --- | --- |\n| c | d |\n\nx‸"),
        (TABLE, &[CtrlShiftEnter, Type("x")], "x‸\n\n| a | b |\n| --- | --- |\n| c | d |"),
        // Behind a table Backspace goes into its last cell.
        ("| a |\n| --- |\n\n‸", &[Backspace], "| a‸ |\n| --- |"),
        ("| a |\n| --- |\n\n‸x", &[Backspace], "| a‸ |\n| --- |\n\nx"),
        // In an empty table either key takes the table.
        ("| ‸ |  |\n| --- | --- |\n|  |  |", &[Backspace], "|"),
        ("x\n\n|  |  |\n| --- | --- |\n|  | ‸ |", &[Delete], "x\n\n|"),
        ("| a |\n| --- |\n\n‸", &[Backspace, Backspace, Backspace], "|"),
    ]);
}

#[test]
fn a_selection_takes_text_out_of_a_table_but_no_cells() {
    check(&[
        (
            "x«y\n\n| ab | c |\n| --- | --- |\n| d‸e | f |",
            &[Backspace],
            "x‸\n\n|  |  |\n| --- | --- |\n| e | f |",
        ),
        ("| a«b | c |\n| --- | --- |\n| d‸e | f |", &[Type("z")], "| az‸ |  |\n| --- | --- |\n| e | f |"),
    ]);
}

#[test]
fn a_selection_over_a_whole_table_takes_the_table() {
    check(&[
        ("x«y\n\n| a | b |\n| --- | --- |\n\nz‸w", &[Backspace], "x|w"),
        // From the start of its first cell or to the end of its last.
        ("| «a | b |\n| --- | --- |\n\nz‸w", &[Backspace], "|w"),
        ("x«y\n\n| a | b‸ |\n| --- | --- |\n\nz", &[Backspace], "x|\n\nz"),
        ("p\n\n| «a |\n| --- |\n\n| b‸ |\n| --- |\n\nq", &[Backspace], "p\n\n|\n\nq"),
    ]);
}

#[test]
fn deleting_the_whole_document_leaves_an_empty_paragraph() {
    check(&[
        ("# «T\n\n- a\n- [ ] b\n\n| c |\n| --- |\n\n```\nd‸\n```", &[Backspace], "|"),
        ("- «a\n\n1. b|", &[Delete], "|"),
        ("---\n\n> a\n\nb|", &[SelectAll, Backspace], "|"),
        ("| «a |\n| --- |\n\n# b‸", &[Backspace], "|"),
        // A document of one block.
        ("# T|", &[SelectAll, Backspace], "|"),
        ("- «a|", &[Backspace], "|"),
        ("> «a|", &[Backspace], "|"),
        ("| «a‸ |\n| --- |", &[Backspace], "|"),
        // Blocks without text at the edges stay when the selection leaves them out.
        ("---\n\n«a\n\nb|\n\n---", &[Backspace], "---\n\n|\n\n---"),
    ]);
}

#[test]
fn a_selection_to_the_end_keeps_the_text_in_front_of_it() {
    check(&[
        ("- a\n  - «b|", &[Backspace], "- a\n  - |"),
        ("- a\n  - «b\n  - c|", &[Backspace], "- a\n  - |"),
        // Blocks in front without text of their own go along.
        ("> «a\n>\n> b|", &[Backspace], "|"),
        ("> - «a\n>   - b|", &[Backspace], "|"),
    ]);
}

#[test]
fn a_cut_table_comes_back_with_a_paste() {
    check(&[("x«y\n\n| a | b |\n| --- | --- |\n\nz‸w", &[Cut], "xy\n\n| a | b |\n| --- | --- |\n\nz‸w")]);
}

#[test]
fn a_line_of_pipes_becomes_a_table() {
    check(&[
        ("x\n\n|", &[Type("| a | b |"), Enter, Type("1")], "x\n\n| a | b |\n| --- | --- |\n| 1‸ |  |"),
        ("|", &[Type("|a|"), Enter], "| a |\n| --- |\n| ‸ |"),
        // A line that is no row of cells is split as usual.
        ("|", &[Type("a | b"), Enter], "a | b\n\n|"),
    ]);
}

#[test]
fn rows_and_columns_come_and_go() {
    let table = "| a‸ | b |\n| :--- | ---: |\n| c | d |";
    let run = |action: fn(&mut Editor)| {
        let mut editor = load(table);
        action(&mut editor);
        assert!(editor.doc().tree().is_valid(editor.doc().schema()));
        show(&editor).trim_end().to_owned()
    };
    assert_eq!(run(|e| e.table_insert_row(true).unwrap()), "| a | b |\n| :--- | ---: |\n| ‸ |  |\n| c | d |");
    // Nothing goes above the head.
    assert_eq!(
        run(|e| e.table_insert_row(false).unwrap()),
        "| a | b |\n| :--- | ---: |\n| ‸ |  |\n| c | d |"
    );
    assert_eq!(
        run(|e| e.table_insert_column(true).unwrap()),
        "| a | ‸ | b |\n| :--- | --- | ---: |\n| c |  | d |"
    );
    assert_eq!(
        run(|e| e.table_insert_column(false).unwrap()),
        "| ‸ | a | b |\n| --- | :--- | ---: |\n|  | c | d |"
    );
    assert_eq!(run(|e| e.table_delete_column().unwrap()), "| b‸ |\n| ---: |\n| d |");
    assert_eq!(run(|e| e.table_delete_row().unwrap()), "| c‸ | d |\n| :--- | ---: |");
    // The last row or column takes the table with it.
    assert_eq!(
        run(|e| {
            e.table_delete_row().unwrap();
            e.table_delete_row().unwrap();
        }),
        "|"
    );
    assert_eq!(
        run(|e| {
            e.table_delete_column().unwrap();
            e.table_delete_column().unwrap();
            e.undo();
        }),
        "| b‸ |\n| ---: |\n| d |"
    );
}

/// A math block is typed and left the way a code block is.
#[test]
fn a_math_block_is_typed_like_code() {
    check(&[
        ("$$|", &[Enter], "$$\n|\n$$"),
        ("$$|", &[Enter, Type("x^2")], "$$\nx^2|\n$$"),
        // Not in the middle of a line, and not with more on it.
        ("a $$|", &[Enter], "a $$\n\n|"),
        // Enter is a line of the formula, and the third one at the end
        // leaves the block.
        ("$$\na|\n$$", &[Enter, Type("b")], "$$\na\nb|\n$$"),
        ("$$\na|\n$$", &[Enter, Enter, Enter], "$$\na\n$$\n\n|"),
        ("$$\na|\n$$", &[CtrlEnter], "$$\na\n$$\n\n|"),
        ("$$\na|\n$$", &[CtrlShiftEnter], "|\n\n$$\na\n$$"),
        // Backspace in an empty one makes it a paragraph again.
        ("$$\n|\n$$", &[Backspace], "|"),
        // Nothing in a formula is Markdown.
        ("$$\n|\n$$", &[Type("**a** [[b]] # c")], "$$\n**a** [[b]] # c|\n$$"),
        // In a line of text a formula is one unit.
        ("|", &[Type("so $x^2$ is")], "so $x^2$ is|"),
        ("so $x^2$|", &[Backspace], "so $x^2|"),
    ]);
}

/// What a drag on a block handle does: the block goes in front of another
/// block or behind it, with everything below it.
#[test]
fn a_block_moves_next_to_another() {
    // The blocks are named by their text.
    let run = |start: &str, block: &str, target: &str, after: bool| {
        let mut editor = load(start);
        let find = |editor: &folio_editor::Editor, text: &str| {
            let tree = editor.doc().tree();
            let found = tree.iter().find(|node| node.text.plain_text().starts_with(text));
            found.map(|node| node.id.clone()).unwrap()
        };
        let (block, target) = (find(&editor, block), find(&editor, target));
        let can = editor.can_move_block_to(&block, &target, after);
        assert_eq!(editor.move_block_to(&block, &target, after).unwrap(), can);
        assert!(editor.doc().tree().is_valid(editor.doc().schema()));
        (can, show(&editor).trim_end().to_owned())
    };
    const DOC: &str = "a|\n\nb\n\nc";
    assert_eq!(run(DOC, "a", "c", true), (true, "b\n\nc\n\na|".to_owned()));
    assert_eq!(run(DOC, "a", "c", false), (true, "b\n\na|\n\nc".to_owned()));
    assert_eq!(run(DOC, "c", "a", false), (true, "c\n\na|\n\nb".to_owned()));
    assert_eq!(run(DOC, "c", "a", true), (true, "a|\n\nc\n\nb".to_owned()));
    // Where it is already, and next to itself.
    assert_eq!(run(DOC, "a", "b", false), (false, DOC.to_owned()));
    assert_eq!(run(DOC, "b", "a", true), (false, DOC.to_owned()));
    assert_eq!(run(DOC, "b", "b", true), (false, DOC.to_owned()));

    // Into a list and out of one, children along.
    const LIST: &str = "x|\n\n- a\n  - b\n- c";
    assert_eq!(run(LIST, "x", "b", true), (true, "- a\n  - b\n\n  x|\n- c".to_owned()));
    assert_eq!(run(LIST, "a", "x", false), (true, "- a\n  - b\n\nx|\n\n- c".to_owned()));
    assert_eq!(run(LIST, "c", "b", false), (true, "x|\n\n- a\n  - c\n  - b".to_owned()));
    // Not into itself.
    assert_eq!(run(LIST, "a", "b", true), (false, LIST.to_owned()));

    // Next to a cell means next to the table, and cells stay.
    const TABLE: &str = "x‸\n\n| a | b |\n| --- | --- |\n\ny";
    assert_eq!(run(TABLE, "y", "b", false), (true, "x‸\n\ny\n\n| a | b |\n| --- | --- |".to_owned()));
    assert_eq!(run(TABLE, "x", "a", true), (true, "| a | b |\n| --- | --- |\n\nx‸\n\ny".to_owned()));
    assert_eq!(run(TABLE, "a", "y", true), (false, TABLE.to_owned()));

    // A handle on the first line of a quote or a callout moves all of it.
    const NOTE: &str = "Intro paragraph.|\n\n> Quote line one\n> quote line two\n\n> [!note] Callout\n> body\n\n- parent\n  - child a\n  - child b\n- second\n\nEnd paragraph.";
    assert_eq!(
        run(NOTE, "Quote line one", "End paragraph.", true),
        (true, "Intro paragraph.|\n\n> [!note] Callout\n> body\n\n- parent\n  - child a\n  - child b\n- second\n\nEnd paragraph.\n\n> Quote line one\n> quote line two".to_owned())
    );
    assert_eq!(
        run(NOTE, "[!note] Callout", "End paragraph.", true),
        (true, "Intro paragraph.|\n\n> Quote line one\n> quote line two\n\n- parent\n  - child a\n  - child b\n- second\n\nEnd paragraph.\n\n> [!note] Callout\n> body".to_owned())
    );
    // Next to the first line of a quote means next to the quote.
    assert_eq!(
        run(NOTE, "End paragraph.", "Quote line one", false),
        (true, "Intro paragraph.|\n\nEnd paragraph.\n\n> Quote line one\n> quote line two\n\n> [!note] Callout\n> body\n\n- parent\n  - child a\n  - child b\n- second".to_owned())
    );
    // A later paragraph moves on its own, and the quote keeps its first.
    const QUOTE: &str = "x|\n\n> a\n>\n> b\n>\n> > c\n\ny";
    assert_eq!(run(QUOTE, "b", "y", true), (true, "x|\n\n> a\n>\n> > c\n\ny\n\nb".to_owned()));
    assert_eq!(run(QUOTE, "y", "a", true), (false, QUOTE.to_owned()));
    assert_eq!(run(QUOTE, "c", "x", false), (true, "> c\n\nx|\n\n> a\n>\n> b\n\ny".to_owned()));
    assert_eq!(run(QUOTE, "x", "c", true), (true, "> a\n>\n> b\n>\n> > c\n>\n> x|\n\ny".to_owned()));

    // One step for undo.
    let mut editor = load(DOC);
    let ids: Vec<_> = editor.doc().tree().iter().map(|node| node.id.clone()).collect();
    assert!(editor.move_block_to(&ids[0], &ids[2], true).unwrap());
    assert!(editor.undo());
    assert_eq!(show(&editor).trim_end(), DOC);
}

/// A drop between two blocks can go as deep as the blocks around it
/// allow: into the list item or the quote above it, or out of them.
#[test]
fn a_drop_chooses_its_depth() {
    // The places at the gap, deepest first, each with the Markdown after
    // a drop there, or `None` where the block is already.
    let run = |start: &str, block: &str, target: &str, after: bool| {
        // A document loads with new ids, so each drop finds its places anew.
        let places = |editor: &folio_editor::Editor| {
            let find = |text: &str| {
                let tree = editor.doc().tree();
                let found = tree.iter().find(|node| node.text.plain_text().starts_with(text));
                found.map(|node| node.id.clone()).unwrap()
            };
            let block = find(block);
            (editor.drop_places(&block, &find(target), after), block)
        };
        (0..places(&load(start)).0.len())
            .map(|pick| {
                let mut editor = load(start);
                let (places, block) = places(&editor);
                let place = &places[pick];
                let moved = editor.move_block_into(&block, place).unwrap();
                assert_eq!(moved, place.moves);
                assert!(editor.doc().tree().is_valid(editor.doc().schema()));
                moved.then(|| show(&editor).trim_end().to_owned())
            })
            .collect::<Vec<_>>()
    };
    const NOTE: &str = "Intro paragraph.|\n\n> Quote line one\n> quote line two\n\n> [!note] Callout\n> body\n\n- parent\n  - child a\n  - child b\n- second\n\nEnd paragraph.";
    let head = "Intro paragraph.|\n\n> Quote line one\n> quote line two\n\n> [!note] Callout\n> body\n\n";
    let some = |tail: &str| Some(format!("{head}{tail}"));
    // In front of "second": into "child b", behind it, or behind "parent".
    assert_eq!(
        run(NOTE, "End paragraph.", "second", false),
        [
            some("- parent\n  - child a\n  - child b\n\n    End paragraph.\n- second"),
            some("- parent\n  - child a\n  - child b\n\n  End paragraph.\n- second"),
            some("- parent\n  - child a\n  - child b\n\nEnd paragraph.\n\n- second"),
        ]
    );
    // Behind a quote: into it or behind it.
    assert_eq!(
        run(NOTE, "End paragraph.", "Quote line one", true),
        [
            Some("Intro paragraph.|\n\n> Quote line one\n> quote line two\n>\n> End paragraph.\n\n> [!note] Callout\n> body\n\n- parent\n  - child a\n  - child b\n- second".to_owned()),
            Some("Intro paragraph.|\n\n> Quote line one\n> quote line two\n\nEnd paragraph.\n\n> [!note] Callout\n> body\n\n- parent\n  - child a\n  - child b\n- second".to_owned()),
        ]
    );
    // Where the block is already, at its own depth, and never into itself.
    assert_eq!(
        run(NOTE, "child b", "second", false),
        [None, some("- parent\n  - child a\n- child b\n- second\n\nEnd paragraph.")]
    );
    assert_eq!(run(NOTE, "parent", "second", false), [None]);
    // A block with children above takes the drop as its first child.
    assert_eq!(
        run(NOTE, "End paragraph.", "child a", false),
        [some("- parent\n\n  End paragraph.\n\n  - child a\n  - child b\n- second")]
    );

    // In front of a quote: into it at its start, or in front of it, from
    // either side of the gap.
    const QUOTE: &str = "Intro paragraph.|\n\n> Quote line one\n> quote line two\n\nEnd paragraph.";
    let into_quote = [
        Some("Intro paragraph.|\n\n> End paragraph.\n>\n> Quote line one\n> quote line two".to_owned()),
        Some("Intro paragraph.|\n\nEnd paragraph.\n\n> Quote line one\n> quote line two".to_owned()),
    ];
    assert_eq!(run(QUOTE, "End paragraph.", "Quote line one", false), into_quote);
    assert_eq!(run(QUOTE, "End paragraph.", "Intro paragraph.", true), into_quote);
    // Into each quote that starts there, the innermost first.
    assert_eq!(
        run("x|\n\n> > a\n\ny", "y", "a", false),
        [
            Some("x|\n\n> > y\n> >\n> > a".to_owned()),
            Some("x|\n\n> y\n>\n> > a".to_owned()),
            Some("x|\n\ny\n\n> > a".to_owned()),
        ]
    );
    // A callout's first line stays first, so nothing goes in front of it,
    // but a quote around a callout takes the block.
    assert_eq!(
        run("x|\n\n> [!note] T\n> body\n\ny", "y", "[!note]", false),
        [Some("x|\n\ny\n\n> [!note] T\n> body".to_owned())]
    );
    assert_eq!(
        run("x|\n\n> > [!note] T\n\ny", "y", "[!note]", false),
        [Some("x|\n\n> y\n>\n> > [!note] T".to_owned()), Some("x|\n\ny\n\n> > [!note] T".to_owned())]
    );
}

/// The add button next to a block handle puts a paragraph behind the
/// block and opens the slash menu there.
#[test]
fn the_add_button_opens_the_slash_menu_below() {
    let run = |start: &str, block: &str| {
        let mut editor = load(start);
        let tree = editor.doc().tree();
        let found = tree.iter().find(|node| node.text.plain_text().starts_with(block));
        let block = found.map(|node| node.id.clone()).unwrap();
        editor.add_below(&block).unwrap();
        assert_eq!(editor.trigger().map(|trigger| trigger.kind), Some(folio_editor::TriggerKind::Slash));
        let added = show(&editor).trim_end().to_owned();
        assert!(editor.undo());
        assert_eq!(show(&editor).trim_end(), start);
        added
    };
    // Behind the whole quote, and behind a list item with its children.
    assert_eq!(run("x|\n\n> a\n> b\n\ny", "a"), "x\n\n> a\n> b\n\n/|\n\ny");
    assert_eq!(run("x|\n\n- a\n  - b\n- c", "a"), "x\n\n- a\n  - b\n\n/|\n\n- c");
    assert_eq!(run("x|\n\n- a\n  - b\n- c", "b"), "x\n\n- a\n  - b\n\n  /|\n- c");
}

/// A table at the start or the end of a document can be left, and the
/// line that was made for it can be taken back.
#[test]
fn a_table_can_be_left() {
    const TABLE: &str = "| a | b |\n| --- | --- |\n| c‸ | d |";
    check(&[
        (TABLE, &[CtrlEnter], "| a | b |\n| --- | --- |\n| c | d |\n\n‸"),
        (TABLE, &[CtrlShiftEnter], "‸\n\n| a | b |\n| --- | --- |\n| c | d |"),
        (TABLE, &[CtrlEnter, Type("x")], "| a | b |\n| --- | --- |\n| c | d |\n\nx‸"),
        // Delete or Backspace in the empty line above takes it away again.
        (TABLE, &[CtrlShiftEnter, Delete], "| ‸a | b |\n| --- | --- |\n| c | d |"),
        (TABLE, &[CtrlShiftEnter, Backspace], "| ‸a | b |\n| --- | --- |\n| c | d |"),
        // Also between blocks, where Backspace goes up as it always did.
        ("x\n\n‸\n\n| a | b |\n| --- | --- |", &[Delete], "x\n\n| ‸a | b |\n| --- | --- |"),
        ("x\n\n‸\n\n| a | b |\n| --- | --- |", &[Backspace], "x‸\n\n| a | b |\n| --- | --- |"),
        // A line with text stays, and so does the only line there is.
        ("x‸\n\n| a | b |\n| --- | --- |", &[Delete], "x‸\n\n| a | b |\n| --- | --- |"),
        ("|", &[Delete, Backspace], "|"),
        // The same in front of code and of a quote.
        ("|\n\n```\nx\n```", &[Delete], "```\n|x\n```"),
        ("|\n\n```\nx\n```", &[Backspace], "```\n|x\n```"),
        ("|\n\n> q", &[Delete], "> |q"),
        // In front of text the two blocks join as before.
        ("|\n\nx", &[Delete], "|x"),
        ("|\n\nx", &[Backspace], "|x"),
        ("|\n\n---\n\nx", &[Delete], "|\n\nx"),
    ]);
}

/// The menu behind the handle of a row or a column.
#[test]
fn a_table_menu_offers_what_applies() {
    use folio_editor::TableAction::*;
    use folio_editor::{TableAxis, TableMenu};

    const TABLE: &str = "| a | b | c |\n| --- | :---: | --- |\n| d | e‸ | f |\n| g | h | i |";
    let run = |start: &str, actions: &[folio_editor::TableAction]| {
        let mut editor = load(start);
        for action in actions {
            editor.table_run(*action).unwrap();
            assert!(editor.doc().tree().is_valid(editor.doc().schema()));
        }
        show(&editor).trim_end().to_owned()
    };
    let editor = load(TABLE);
    assert_eq!(
        editor.table_actions(TableAxis::Row),
        [InsertRowAbove, InsertRowBelow, MoveRowDown, DeleteRow, DeleteTable]
    );
    assert_eq!(
        editor.table_actions(TableAxis::Column),
        [
            InsertColumnLeft,
            InsertColumnRight,
            MoveColumnLeft,
            MoveColumnRight,
            AlignLeft,
            AlignRight,
            AlignNone,
            DeleteColumn,
            DeleteTable
        ]
    );
    // The head stays the head: nothing goes above it and it does not move
    // or go.
    let head = load("| a‸ | b |\n| --- | --- |\n| c | d |");
    assert_eq!(head.table_actions(TableAxis::Row), [InsertRowBelow, DeleteTable]);
    assert!(load("text|").table_actions(TableAxis::Row).is_empty());

    assert_eq!(
        run(TABLE, &[MoveRowDown]),
        "| a | b | c |\n| --- | :---: | --- |\n| g | h | i |\n| d | e‸ | f |"
    );
    assert_eq!(run(TABLE, &[MoveRowDown, MoveRowUp]), TABLE);
    assert_eq!(run(TABLE, &[MoveRowUp]), TABLE, "the row below the head stays below it");
    assert_eq!(
        run(TABLE, &[InsertRowAbove]),
        "| a | b | c |\n| --- | :---: | --- |\n|  | ‸ |  |\n| d | e | f |\n| g | h | i |"
    );
    // A column takes its alignment along.
    assert_eq!(
        run(TABLE, &[MoveColumnRight]),
        "| a | c | b |\n| --- | --- | :---: |\n| d | f | e‸ |\n| g | i | h |"
    );
    assert_eq!(
        run(TABLE, &[MoveColumnLeft]),
        "| b | a | c |\n| :---: | --- | --- |\n| e‸ | d | f |\n| h | g | i |"
    );
    assert_eq!(run(TABLE, &[MoveColumnLeft, MoveColumnLeft]), run(TABLE, &[MoveColumnLeft]));
    assert_eq!(
        run(TABLE, &[AlignRight]),
        "| a | b | c |\n| --- | ---: | --- |\n| d | e‸ | f |\n| g | h | i |"
    );
    assert_eq!(run(TABLE, &[AlignNone]), "| a | b | c |\n| --- | --- | --- |\n| d | e‸ | f |\n| g | h | i |");
    assert_eq!(run(TABLE, &[AlignCenter]), TABLE, "it is centered already");
    assert_eq!(run(TABLE, &[DeleteTable]), "‸".replace('‸', "|"));
    assert_eq!(run(&format!("x\n\n{TABLE}\n\ny"), &[DeleteTable]), "x\n\n|\n\ny");

    // Each action is one step for undo.
    let mut editor = load(TABLE);
    editor.table_run(MoveColumnRight).unwrap();
    editor.table_run(AlignLeft).unwrap();
    assert!(editor.undo() && editor.undo());
    assert_eq!(show(&editor).trim_end(), TABLE);

    // The menu: a list with a highlight that runs what is picked.
    let mut editor = load(TABLE);
    let mut menu = TableMenu::default();
    menu.open(&editor, TableAxis::Row);
    assert!(menu.is_open());
    menu.step(false);
    assert_eq!(menu.items()[menu.highlight()], DeleteTable);
    menu.step(true);
    menu.step(true);
    menu.step(true);
    assert_eq!(menu.items()[menu.highlight()], MoveRowDown);
    menu.commit(&mut editor).unwrap();
    assert!(!menu.is_open());
    assert_eq!(show(&editor).trim_end(), run(TABLE, &[MoveRowDown]));
    menu.open(&load("text|"), TableAxis::Column);
    assert!(!menu.is_open(), "there is no table");

    // A handle puts the caret into its row or column first.
    let mut editor = load(TABLE);
    let table = editor.table_position().unwrap();
    assert_eq!((table.row, table.column, table.rows, table.columns), (1, 1, 3, 3));
    assert!(editor.go_to_table_cell(&table.table, 2, 0).unwrap());
    assert_eq!(
        show(&editor).trim_end(),
        "| a | b | c |\n| --- | :---: | --- |\n| d | e | f |\n| g‸ | h | i |"
    );
    assert!(!editor.go_to_table_cell(&table.table, 5, 0).unwrap());
}

#[test]
fn words_move_select_and_delete() {
    check(&[
        ("one two| three", &[WordLeft], "one |two three"),
        ("one |two three", &[WordRight], "one two| three"),
        ("one| two.", &[WordRight, WordRight], "one two.|"),
        ("one |two three", &[SelectWordRight, Bold], "one **«two|** three"),
        ("one two|", &[DeleteWordLeft], "one |"),
        ("one two|", &[DeleteWordLeft, Undo], "one two|"),
        ("a|\n\nb", &[WordRight], "a\n\n|b"),
    ]);
}

#[test]
fn tab_moves_every_selected_item() {
    check(&[
        ("- a\n- «b\n- c|\n- d", &[Tab], "- a\n  - «b\n  - c|\n- d"),
        ("- a\n  - «b\n  - c|\n  - d", &[ShiftTab], "- a\n- «b\n- c|\n  - d"),
        ("- a\n- «b\n- c|", &[Tab, Undo], "- a\n- «b\n- c|"),
    ]);
}

#[test]
fn pasting_and_cutting() {
    check(&[
        ("a|b", &[Paste("**x**")], "a**x**|b"),
        ("a|b", &[Paste("x\n\n- y\n- z")], "ax\n\n- y\n- z|b"),
        ("|", &[Paste("# h\n\ntext")], "# h\n\ntext|"),
        ("a|b", &[Paste("# h")], "ah|b"),
        ("- a|", &[Paste("b\n\nc")], "- ab\n\nc|"),
        ("a|b", &[Paste("---\n\n```\nx\n```")], "a\n\n---\n\n```\nx\n```\n\n|b"),
        ("```\na|\n```", &[Paste("x\n\ny")], "```\nax\n\ny|\n```"),
        ("a «**b** c| d", &[Cut], "a **b** c| d"),
        ("# a«b\n\n- c|d", &[Cut], "# ab\n\n- c|d"),
        ("a|b", &[Paste("x\n\ny"), Undo], "a|b"),
    ]);
}

#[test]
fn undo_takes_back_one_step_and_restores_the_selection() {
    check(&[
        ("a|b", &[Enter, Undo], "a|b"),
        ("a|b", &[Enter, Undo, Redo], "a\n\n|b"),
        ("a\n\n|b", &[Backspace, Undo], "a\n\n|b"),
        ("a «b| c", &[Bold, Undo], "a «b| c"),
        ("a «b| c", &[Bold, Undo, Redo], "a **«b|** c"),
        ("- a\n- b|", &[Tab, Undo], "- a\n- b|"),
        ("a«b\n\nc|d", &[Backspace, Undo], "a«b\n\nc|d"),
        // Typing undoes a word at a time.
        ("|", &[Type("one two"), Undo], "one |"),
        ("|", &[Type("one two"), Undo, Undo], "|"),
        ("|", &[Type("one two"), Undo, Undo, Redo, Redo], "one two|"),
        ("ab|", &[Backspace, Backspace, Undo], "ab|"),
        ("|", &[Undo, Redo], "|"),
        ("a|", &[Type("b"), Enter, Type("c"), Undo, Undo, Undo], "a|"),
    ]);
}

#[test]
fn a_block_turns_into_another_kind() {
    let mut editor = load("- a|\n  - b");
    editor.turn_into(kind::HEADING, Attrs::from([(attr::LEVEL.to_owned(), 2i64.into())])).unwrap();
    // A heading has no children, so the child moves out behind it.
    assert_eq!(show(&editor), "## a|\n\n- b\n");
    editor.undo();
    assert_eq!(show(&editor), "- a|\n  - b\n");
}

/// Milkdown saves an empty ticked task before a code block in a broken
/// form, so mindstream checks that Folio does not.
#[test]
fn code_goes_below_and_inside_an_empty_ticked_task() {
    struct NoNotes;
    impl folio_editor::CompletionSource for NoNotes {
        fn items(&self, _: folio_editor::TriggerKind, _: &str) -> Vec<folio_editor::CompletionItem> {
            Vec::new()
        }
    }
    let slash = |editor: &mut Editor, query: &str| {
        let mut menu = folio_editor::CompletionMenu::default();
        for c in format!("/{query}").chars() {
            editor.insert(&c.to_string()).unwrap();
            menu.update(editor, &NoNotes);
        }
        assert!(menu.commit(editor).unwrap());
    };
    let ticked = || {
        let mut editor = load("|");
        editor.run_tool(Tool::TaskList).unwrap();
        let task = editor.doc().tree().iter().next().unwrap().id.clone();
        editor.toggle_task(&task).unwrap();
        assert_eq!(show(&editor), "- [x] |\n");
        editor
    };
    let saved = |mut editor: Editor| {
        press(&mut editor, Type("let a = 1;"));
        let blocks = editor.doc().tree().to_blocks();
        let saved = folio_markdown::export_checked(&blocks).unwrap();
        assert_eq!(folio_markdown::import(&saved), blocks);
        saved
    };
    const BELOW: &str = "- [x] <br>\n\n```\nlet a = 1;\n```\n";
    const INSIDE: &str = "- [x] <br>\n\n  ```\n  let a = 1;\n  ```\n";

    // The tool keeps the task, which is not an empty paragraph.
    let mut editor = ticked();
    editor.run_tool(Tool::CodeBlock).unwrap();
    assert_eq!(saved(editor), BELOW);
    // The slash command turns the block it is typed in, so it goes on the
    // line below the task.
    let mut editor = ticked();
    press(&mut editor, CtrlEnter);
    slash(&mut editor, "code");
    assert_eq!(saved(editor), BELOW);
    let mut editor = ticked();
    let task = editor.doc().tree().iter().next().unwrap().id.clone();
    editor.add_below(&task).unwrap();
    press(&mut editor, Backspace);
    slash(&mut editor, "code");
    assert_eq!(saved(editor), BELOW);

    // In a paragraph inside the task.
    let mut editor = load("- [x] <br>\n\n  |");
    editor.run_tool(Tool::CodeBlock).unwrap();
    assert_eq!(saved(editor), INSIDE);
    let mut editor = load("- [x] <br>\n\n  |");
    slash(&mut editor, "code");
    assert_eq!(saved(editor), INSIDE);
}

mod random {
    use std::sync::Arc;

    use folio_editor::{Editor, Selection};
    use folio_markdown::{Syntax, attr, parse_inline};
    use folio_model::{Affinity, AttrValue, Doc, Position, Schema, TextKind, kind};
    use proptest::prelude::*;

    use super::{Key, load, press};

    #[derive(Clone, Debug)]
    enum Step {
        Key(bool, Key),
        /// Select between two places, each a block and a unit, both taken
        /// modulo what exists.
        Select(bool, (usize, usize), (usize, usize)),
        Sync,
    }

    fn arb_key() -> impl Strategy<Value = Key> {
        prop_oneof![
            4 => prop::sample::select(vec!["a", " ", "*", "# ", "- ", "> ", "1. ", "[ ] ", "`", "é", "```", "---", "|a|b|", "$", "$$"])
                .prop_map(Key::Type),
            2 => Just(Key::Enter),
            1 => Just(Key::CtrlEnter),
            1 => prop::sample::select(vec!["x", "a\n\n- b\n  - c", "# h", "```\nc\n```\n\n> q", "| t |\n|---|\n| u |"]).prop_map(Key::Paste),
            1 => Just(Key::Cut),
            1 => (0..32usize).prop_map(Key::Table),
            1 => Just(Key::WordLeft),
            1 => Just(Key::SelectWordRight),
            1 => Just(Key::DeleteWordLeft),
            1 => Just(Key::CtrlShiftEnter),
            2 => Just(Key::Backspace),
            1 => Just(Key::Delete),
            1 => Just(Key::Tab),
            1 => Just(Key::ShiftTab),
            1 => Just(Key::Up),
            1 => Just(Key::Down),
            1 => Just(Key::Bold),
            1 => Just(Key::Code),
            2 => Just(Key::Undo),
            1 => Just(Key::Redo),
        ]
    }

    fn arb_step() -> impl Strategy<Value = Step> {
        let place = || (0..12usize, 0..8usize);
        prop_oneof![
            8 => (any::<bool>(), arb_key()).prop_map(|(first, key)| Step::Key(first, key)),
            2 => (any::<bool>(), place(), place()).prop_map(|(first, anchor, head)| Step::Select(first, anchor, head)),
            1 => Just(Step::Sync),
        ]
    }

    fn place(editor: &Editor, (block, unit): (usize, usize)) -> Option<Position> {
        let tree = editor.doc().tree();
        let schema = editor.doc().schema();
        let texts: Vec<_> =
            tree.iter().filter(|node| schema.spec(&node.kind).text != TextKind::None).collect();
        let node = texts.get(block % texts.len().max(1))?;
        let units = node.text.units();
        let offset = units[..unit % (units.len() + 1)].iter().map(|unit| unit.kind.len()).sum();
        Some(Position::new(node.id.clone(), offset, Affinity::After))
    }

    fn sync(a: &mut Editor, b: &mut Editor) {
        let to_b = a.doc().encode_update(Some(&b.doc().state_vector())).unwrap();
        let to_a = b.doc().encode_update(Some(&a.doc().state_vector())).unwrap();
        b.apply_update(&to_b).unwrap();
        a.apply_update(&to_a).unwrap();
    }

    fn deliver(a: &mut Editor, b: &mut Editor) {
        loop {
            let (to_b, to_a) = (a.doc().take_updates(), b.doc().take_updates());
            if to_b.is_empty() && to_a.is_empty() {
                return;
            }
            for update in to_b {
                b.apply_update(&update).unwrap();
            }
            for update in to_a {
                a.apply_update(&update).unwrap();
            }
        }
    }

    /// The rule of the block buffer, with every command in play.
    fn sound(editor: &Editor) -> Result<(), TestCaseError> {
        let doc = editor.doc();
        prop_assert!(doc.tree().is_valid(doc.schema()));
        prop_assert!(doc.cache_is_current(), "the cached tree follows every change");
        if let Some(buffer) = editor.buffer() {
            let kind = doc.kind(buffer.block()).unwrap_or_default();
            if doc.schema().spec(&kind).text == TextKind::Rich {
                let stored = doc.inline(buffer.block());
                // A heading's buffer starts with the prefix of its level.
                let (level, parsed) = match Syntax::standard().parse_heading(buffer.text()) {
                    Some((level, parsed)) if kind == kind::HEADING => (Some(level), parsed),
                    _ => (None, parse_inline(buffer.text())),
                };
                if kind == kind::HEADING {
                    let stored = doc.attr(buffer.block(), attr::LEVEL);
                    prop_assert_eq!(level.map(|level| AttrValue::Int(level.into())), stored);
                }
                // A paragraph whose buffer reads as a heading is one.
                if kind == kind::PARAGRAPH {
                    prop_assert!(
                        Syntax::standard().parse_heading(buffer.text()).is_none(),
                        "paragraph with buffer {:?}",
                        buffer.text()
                    );
                }
                prop_assert_eq!(
                    Some(parsed.content),
                    stored,
                    "buffer {:?} of a {} with {:?}",
                    buffer.text(),
                    kind,
                    editor.selection()
                );
            }
            prop_assert!(editor.selection().is_some());
        }
        Ok(())
    }

    fn start() -> (Editor, Editor) {
        let mut a = load(
            "# Title\n\nfirst **bold** |text\n\n- one\n  - two\n- [ ] three\n\n> quote\n\n```\ncode\n```\n\n---\n\n| h1 | h2 |\n| --- | --- |\n| c1 | c2 |\n\nlast",
        );
        let mut b = Editor::new(Doc::new(Arc::new(Schema::core())));
        sync(&mut a, &mut b);
        a.doc().share_updates();
        b.doc().share_updates();
        let start = place(&b, (0, 0)).unwrap();
        b.focus(&start).unwrap();
        (a, b)
    }

    #[test]
    fn undo_that_brings_a_heading_back_brings_its_level_along() {
        use Key::*;
        let (_, mut b) = start();
        for key in [DeleteWordLeft, Enter, Undo, Type("# "), Undo, Down, Undo, Undo, Undo] {
            press(&mut b, key);
            sound(&b).unwrap_or_else(|error| panic!("after {key:?}: {error}"));
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: std::env::var_os("PROPTEST_CASES").map_or(300, |_| ProptestConfig::default().cases),
            ..ProptestConfig::default()
        })]

        /// Two people press keys in the same document and sync now and
        /// then. No key fails, the tree stays valid, each buffer stays in
        /// step with its block, and both end up with the same document.
        #[test]
        fn any_keys_on_two_replicas_keep_the_document_sound(steps in prop::collection::vec(arb_step(), 0..40)) {
            let (mut a, mut b) = start();

            for step in steps {
                match step {
                    Step::Key(first, key) => {
                        let editor = if first { &mut a } else { &mut b };
                        if editor.buffer().is_some() {
                            press(editor, key);
                        }
                    }
                    Step::Select(first, anchor, head) => {
                        let editor = if first { &mut a } else { &mut b };
                        if let (Some(anchor), Some(head)) = (place(editor, anchor), place(editor, head)) {
                            editor.select(&Selection { anchor, head }).unwrap();
                        }
                    }
                    Step::Sync => deliver(&mut a, &mut b),
                }
                sound(&a)?;
                sound(&b)?;
            }
            deliver(&mut a, &mut b);
            sound(&a)?;
            sound(&b)?;
            prop_assert_eq!(a.doc().tree().to_blocks(), b.doc().tree().to_blocks());
        }
    }
}
