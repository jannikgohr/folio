//! The widget driven without a window: keys and clicks go in through
//! Masonry's test harness, and the editor's state comes out as a scenario.

use folio_editor::scenario::show;
use folio_masonry::{FolioAction, FolioView, open};
use masonry::core::keyboard::{Key, KeyState, KeyboardEvent, Modifiers, NamedKey};
use masonry::core::{Ime, NewWidget, PointerButton, TextEvent};
use masonry::kurbo::{Point, Size};
use masonry::testing::TestHarness;
use masonry::theme::default_property_set;

fn harness(markdown: &str) -> TestHarness<FolioView> {
    let view = NewWidget::new(FolioView::new(open(markdown), None));
    let mut harness = TestHarness::create_with_size(default_property_set(), view, Size::new(760.0, 900.0));
    let root = harness.root_id();
    harness.focus_on(Some(root));
    harness
}

fn press(harness: &mut TestHarness<FolioView>, key: Key, modifiers: Modifiers) {
    let event = KeyboardEvent { key, modifiers, state: KeyState::Down, ..Default::default() };
    harness.process_text_event(TextEvent::Keyboard(event));
}

fn named(harness: &mut TestHarness<FolioView>, key: NamedKey) {
    press(harness, Key::Named(key), Modifiers::default());
}

fn state(harness: &TestHarness<FolioView>) -> String {
    show(harness.root_widget().editor())
}

#[test]
fn keys_reach_the_editor() {
    let mut harness = harness("one\n\ntwo");
    assert_eq!(state(&harness), "|one\n\ntwo\n");

    harness.keyboard_type_chars("# ");
    assert_eq!(state(&harness), "# |one\n\ntwo\n");
    named(&mut harness, NamedKey::ArrowRight);
    named(&mut harness, NamedKey::Enter);
    assert_eq!(state(&harness), "# o\n\n|ne\n\ntwo\n");
    named(&mut harness, NamedKey::Backspace);
    assert_eq!(state(&harness), "# o|ne\n\ntwo\n");

    // Down goes to the next block.
    named(&mut harness, NamedKey::ArrowDown);
    named(&mut harness, NamedKey::End);
    assert_eq!(state(&harness), "# one\n\ntwo|\n");
    press(&mut harness, Key::Named(NamedKey::Home), Modifiers::SHIFT);
    press(&mut harness, Key::Character("b".into()), Modifiers::CONTROL);
    assert_eq!(state(&harness), "# one\n\n**|two«**\n");
    press(&mut harness, Key::Character("z".into()), Modifiers::CONTROL);
    assert_eq!(state(&harness), "# one\n\n|two«\n");
}

#[test]
fn a_click_puts_the_caret_into_a_block() {
    let mut harness = harness("first\n\n- item one\n- item two");
    // Far to the right of the last line.
    harness.mouse_move(Point::new(700.0, 110.0));
    harness.mouse_button_press(PointerButton::Primary);
    harness.mouse_button_release(PointerButton::Primary);
    assert_eq!(state(&harness), "first\n\n- item one\n- item two|\n");
    // Dragging back to the first block selects across blocks.
    harness.mouse_button_press(PointerButton::Primary);
    harness.mouse_move(Point::new(0.0, 0.0));
    harness.mouse_button_release(PointerButton::Primary);
    assert_eq!(state(&harness), "|first\n\n- item one\n- item two«\n");
}

/// Draw the sample document. The picture goes to `target/` for a person to
/// look at. The test only requires that drawing works and shows something.
#[test]
fn the_sample_document_renders() {
    let mut harness = harness(include_str!("../src/sample.md"));
    harness.keyboard_type_chars("Hello ");
    let image = harness.render();
    let dark = image.pixels().filter(|pixel| pixel.0[0] < 0x80).count();
    assert!(dark > 2000, "text was drawn: {dark} dark pixels");
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/folio-demo.png");
    image.save(out).unwrap();
}

#[test]
fn down_at_the_end_of_code_opens_a_paragraph() {
    let mut harness = harness("```\ncode\n```");
    // Past the closing fence.
    named(&mut harness, NamedKey::ArrowDown);
    named(&mut harness, NamedKey::ArrowDown);
    assert_eq!(state(&harness), "```\ncode\n```\n\n|\n");
    // Ctrl+Enter does the same from anywhere in the block.
    named(&mut harness, NamedKey::ArrowUp);
    press(&mut harness, Key::Named(NamedKey::Enter), Modifiers::CONTROL);
    assert_eq!(state(&harness), "```\ncode\n```\n\n|\n\n<br>\n");
    // AltGr, which Windows reports as Ctrl and Alt, types a character.
    press(&mut harness, Key::Character("@".into()), Modifiers::CONTROL | Modifiers::ALT);
    assert_eq!(state(&harness), "```\ncode\n```\n\n@|\n\n<br>\n");
}

#[test]
fn up_at_the_start_of_code_opens_a_paragraph() {
    let mut harness = harness("```\ncode\n```\n\nlast");
    // Past the opening fence.
    named(&mut harness, NamedKey::ArrowUp);
    named(&mut harness, NamedKey::ArrowUp);
    assert_eq!(state(&harness), "|\n\n```\ncode\n```\n\nlast\n");
    // Up in an ordinary first block does nothing.
    named(&mut harness, NamedKey::ArrowUp);
    assert_eq!(state(&harness), "|\n\n```\ncode\n```\n\nlast\n");
}

fn shown(harness: &TestHarness<FolioView>) -> Vec<String> {
    harness.root_widget().shown_texts().into_iter().map(str::to_owned).collect()
}

#[test]
fn markers_show_around_the_caret_only() {
    let mut harness = harness("plain **bold** and [[Note|a note]]\n\nsecond *block*");
    // The caret is at the start, away from every construct.
    assert_eq!(shown(&harness), ["plain bold and a note", "second block"]);
    for _ in 0..6 {
        named(&mut harness, NamedKey::ArrowRight);
    }
    assert_eq!(shown(&harness), ["plain **bold** and a note", "second block"]);
    named(&mut harness, NamedKey::End);
    assert_eq!(shown(&harness), ["plain bold and [[Note|a note]]", "second block"]);
    named(&mut harness, NamedKey::ArrowDown);
    assert_eq!(shown(&harness), ["plain bold and a note", "second *block*"]);
}

#[test]
fn a_heading_shows_its_prefix_while_the_caret_is_in_it() {
    let mut harness = harness("## Title\n\ntext");
    assert_eq!(shown(&harness), ["## Title", "text"]);
    named(&mut harness, NamedKey::ArrowDown);
    assert_eq!(shown(&harness), ["Title", "text"]);
}

#[test]
fn only_changed_blocks_are_laid_out_again() {
    let mut harness = harness("one\n\ntwo\n\nthree\n\n- four\n- five");
    harness.keyboard_type_chars("x");
    assert_eq!(harness.root_widget().laid_out(), 1, "typing touches one block");
    named(&mut harness, NamedKey::ArrowRight);
    assert_eq!(harness.root_widget().laid_out(), 0, "moving the caret touches none");
    named(&mut harness, NamedKey::Enter);
    assert_eq!(harness.root_widget().laid_out(), 2, "a split makes two");
}

#[test]
fn a_click_ticks_a_task_and_the_clipboard_takes_markdown() {
    let mut harness = harness("- [ ] buy some milk");
    harness.mouse_move(Point::new(42.0, 44.0));
    harness.mouse_button_press(PointerButton::Primary);
    harness.mouse_button_release(PointerButton::Primary);
    assert_eq!(state(&harness), "- [x] |buy some milk\n");

    // The harness cannot click twice in a row, so the word is selected
    // with the keyboard.
    press(&mut harness, Key::Named(NamedKey::ArrowRight), Modifiers::CONTROL);
    named(&mut harness, NamedKey::ArrowRight);
    press(&mut harness, Key::Named(NamedKey::ArrowRight), Modifiers::CONTROL | Modifiers::SHIFT);
    assert_eq!(state(&harness), "- [x] buy «some| milk\n");
    press(&mut harness, Key::Character("c".into()), Modifiers::CONTROL);
    assert_eq!(harness.clipboard_contents(), "some");
    press(&mut harness, Key::Character("x".into()), Modifiers::CONTROL);
    assert_eq!(state(&harness), "- [x] buy | milk\n");
    harness.process_text_event(TextEvent::ClipboardPaste("**all**\n\n- the".to_owned()));
    assert_eq!(state(&harness), "- [x] buy **all**\n- the| milk\n");
}

#[test]
fn ticking_a_task_leaves_the_scroll_alone() {
    let mut harness = harness(&format!("- [ ] buy some milk\n\n{}", "A paragraph.\n\n".repeat(200)));
    for _ in 0..20 {
        named(&mut harness, NamedKey::PageDown);
    }
    assert!(!state(&harness).starts_with("- [ ] |"));
    harness.mouse_move(Point::new(300.0, 300.0));
    harness.mouse_wheel(masonry::kurbo::Vec2::new(0.0, 100_000.0));
    assert_eq!(harness.root_widget().scroll(), 0.0);

    harness.mouse_move(Point::new(42.0, 44.0));
    harness.mouse_button_press(PointerButton::Primary);
    harness.mouse_button_release(PointerButton::Primary);
    assert!(state(&harness).starts_with("- [x] buy some milk\n"));
    assert_eq!(harness.root_widget().scroll(), 0.0);
}

#[test]
fn composed_text_shows_before_it_is_committed() {
    let mut harness = harness("ab");
    named(&mut harness, NamedKey::ArrowRight);
    harness.process_text_event(TextEvent::Ime(Ime::Preedit("にほ".to_owned(), Some((6, 6)))));
    assert_eq!(shown(&harness), ["aにほb"]);
    assert_eq!(state(&harness), "a|b\n", "the document does not have it yet");
    // Keys go to the input method while it composes.
    named(&mut harness, NamedKey::Backspace);
    assert_eq!(state(&harness), "a|b\n");
    harness.process_text_event(TextEvent::Ime(Ime::Preedit(String::new(), None)));
    harness.process_text_event(TextEvent::Ime(Ime::Commit("日本".to_owned())));
    assert_eq!(shown(&harness), ["a日本b"]);
    assert_eq!(state(&harness), "a日本|b\n");
}

#[test]
fn the_host_hears_about_unsaved_changes_and_saves() {
    let dir = std::env::temp_dir().join(format!("folio-widget-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("note.md");
    let view = NewWidget::new(FolioView::new(open("a"), Some(path.clone())));
    let mut harness = TestHarness::create_with_size(default_property_set(), view, Size::new(400.0, 300.0));
    let root = harness.root_id();
    harness.focus_on(Some(root));

    harness.keyboard_type_chars("b");
    let (action, _) = harness.pop_action::<FolioAction>().unwrap();
    assert_eq!(action, FolioAction::Status { unsaved: true, message: None });
    harness.keyboard_type_chars("c");
    assert!(harness.pop_action::<FolioAction>().is_none(), "one notice per change of state");

    press(&mut harness, Key::Character("s".into()), Modifiers::CONTROL);
    let (action, _) = harness.pop_action::<FolioAction>().unwrap();
    assert!(matches!(action, FolioAction::Status { unsaved: false, message: Some(_) }), "{action:?}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "bca\n");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_screen_reader_gets_blocks_text_and_the_caret() {
    use masonry::accesskit::{Role, Toggled};

    let mut harness = harness("# Title\n\nsome **bold** text\n\n- [x] done");
    named(&mut harness, NamedKey::ArrowDown);
    named(&mut harness, NamedKey::Home);
    for _ in 0..3 {
        named(&mut harness, NamedKey::ArrowRight);
    }
    press(&mut harness, Key::Named(NamedKey::ArrowRight), Modifiers::SHIFT);

    // The tree is brought up to date when the window is drawn.
    let _ = harness.render();
    let root = harness.access_node(harness.root_id()).unwrap();
    let blocks: Vec<_> = root.children().collect();
    let roles: Vec<Role> = blocks.iter().map(|block| block.role()).collect();
    assert_eq!(roles, [Role::Heading, Role::Paragraph, Role::ListItem]);
    assert_eq!(blocks[0].data().level(), Some(1));
    assert_eq!(blocks[2].toggled(), Some(Toggled::True));
    let texts: Vec<String> =
        blocks.iter().map(|block| block.children().filter_map(|run| run.value()).collect()).collect();
    assert_eq!(texts, ["Title", "some bold text", "done"]);
    assert!(blocks.iter().all(|block| block.children().all(|run| run.role() == Role::TextRun)));

    // The fourth character of the paragraph is selected.
    let selection = root.text_selection().expect("the caret is told");
    assert_eq!(selection.text(), "e");
}

/// A note of about a megabyte: over twenty thousand blocks.
fn large_note() -> String {
    let mut out = String::new();
    let mut n = 0;
    while out.len() < 1_000_000 {
        out.push_str(&format!(
            "## Section {n}\n\nA paragraph with **bold** and a [link](https://example.com/{n}), long enough to wrap around once on a narrow screen.\n\n- An item\n  - A nested item\n- [ ] A task\n\n"
        ));
        n += 1;
    }
    out
}

#[test]
fn a_large_note_lays_out_only_what_is_on_the_screen() {
    use std::time::Instant;

    let markdown = large_note();
    let start = Instant::now();
    let mut harness = harness(&markdown);
    let opened = start.elapsed();
    let blocks = harness.root_widget().editor().doc().tree().iter().count();
    assert!(blocks > 20_000, "{blocks} blocks");
    let laid = harness.root_widget().laid_count();
    assert!(laid < 150, "{laid} of {blocks} blocks are laid out");

    let start = Instant::now();
    harness.keyboard_type_chars("x");
    let typed = start.elapsed();
    assert_eq!(harness.root_widget().laid_out(), 1, "typing lays out one block");

    // The wheel scrolls, and the caret stays where it was in the text.
    harness.mouse_move(Point::new(300.0, 300.0));
    harness.mouse_wheel(masonry::kurbo::Vec2::new(0.0, -2000.0));
    assert!(harness.root_widget().scroll() > 1000.0, "scrolled to {}", harness.root_widget().scroll());
    assert!(harness.root_widget().laid_count() < 150);
    assert!(state(&harness).starts_with("## x|Section 0"));

    // Typing brings the caret back onto the screen.
    harness.keyboard_type_chars("y");
    assert!(harness.root_widget().scroll() < 50.0);

    // Ctrl+End is not bound, so walk down with Page Down.
    let start = Instant::now();
    for _ in 0..20 {
        named(&mut harness, NamedKey::PageDown);
    }
    let paged = start.elapsed() / 20;
    assert!(harness.root_widget().scroll() > 5000.0, "paged to {}", harness.root_widget().scroll());

    println!("open {opened:?}, type {typed:?}, page down {paged:?}");
    // Timings only mean something with optimizations on.
    if !cfg!(debug_assertions) {
        assert!(opened.as_millis() < 1000, "opening took {opened:?}");
        assert!(typed.as_millis() < 8, "a key took {typed:?}");
    }
}

#[test]
fn the_find_bar_takes_the_keyboard() {
    let mut harness = harness("one two\n\ntwo three two");
    press(&mut harness, Key::Character("f".into()), Modifiers::CONTROL);
    harness.keyboard_type_chars("two");
    assert_eq!(state(&harness), "|one two\n\ntwo three two\n", "typing goes to the bar");
    {
        let root = harness.root_widget();
        let bar = root.find_bar().unwrap();
        assert_eq!((bar.query.as_str(), bar.matches().len()), ("two", 3));
    }

    named(&mut harness, NamedKey::Enter);
    assert_eq!(state(&harness), "one «two|\n\ntwo three two\n");
    named(&mut harness, NamedKey::Enter);
    assert_eq!(state(&harness), "one two\n\n«two| three two\n");
    press(&mut harness, Key::Named(NamedKey::Enter), Modifiers::SHIFT);
    assert_eq!(state(&harness), "one «two|\n\ntwo three two\n");

    // Tab goes to the replacement, Enter replaces and moves on.
    named(&mut harness, NamedKey::Tab);
    harness.keyboard_type_chars("2");
    named(&mut harness, NamedKey::Enter);
    assert_eq!(state(&harness), "one 2\n\n«two| three two\n");
    press(&mut harness, Key::Named(NamedKey::Enter), Modifiers::CONTROL);
    assert_eq!(state(&harness), "one 2\n\n2 three 2|\n");
    // Undo still works while the bar is open, and Escape closes it.
    press(&mut harness, Key::Character("z".into()), Modifiers::CONTROL);
    assert_eq!(state(&harness), "one 2\n\n«two| three two\n");
    named(&mut harness, NamedKey::Escape);
    assert!(harness.root_widget().find_bar().is_none());
    harness.keyboard_type_chars("x");
    assert_eq!(state(&harness), "one 2\n\nx| three two\n");
    let _ = harness.render();
}

#[test]
fn the_completion_menu_offers_what_the_host_knows() {
    use folio_editor::{CompletionItem, CompletionSource, TriggerKind};

    struct Notes;
    impl CompletionSource for Notes {
        fn items(&self, _: TriggerKind, query: &str) -> Vec<CompletionItem> {
            ["Garden", "Garlic", "Notes"]
                .iter()
                .filter(|title| title.to_lowercase().starts_with(&query.to_lowercase()))
                .map(|title| CompletionItem::insert(*title, format!("[[{title}]]")))
                .collect()
        }
    }
    let view = NewWidget::new(FolioView::new(open("see"), None).with_completions(Notes));
    let mut harness = TestHarness::create_with_size(default_property_set(), view, Size::new(500.0, 300.0));
    let root = harness.root_id();
    harness.focus_on(Some(root));
    named(&mut harness, NamedKey::End);

    harness.keyboard_type_chars(" [[g");
    assert_eq!(harness.root_widget().menu().items().len(), 2);
    let _ = harness.render();
    // Down and Enter go to the menu, not to the document.
    named(&mut harness, NamedKey::ArrowDown);
    named(&mut harness, NamedKey::Enter);
    assert_eq!(harness.root_widget().editor().buffer().unwrap().text(), "see [[Garlic]]");
    assert!(!harness.root_widget().menu().is_open());

    // Escape closes the menu, and Enter is Enter again.
    harness.keyboard_type_chars(" [[n");
    named(&mut harness, NamedKey::Escape);
    named(&mut harness, NamedKey::Enter);
    assert_eq!(harness.root_widget().editor().doc().tree().blocks.len(), 2);
}

#[test]
fn the_slash_menu_needs_no_host() {
    let view = NewWidget::new(FolioView::new(open("a\n\n<br>"), None));
    let mut harness = TestHarness::create_with_size(default_property_set(), view, Size::new(500.0, 300.0));
    let root = harness.root_id();
    harness.focus_on(Some(root));
    named(&mut harness, NamedKey::ArrowDown);

    harness.keyboard_type_chars("/");
    assert_eq!(harness.root_widget().menu().items().len(), 12);
    let _ = harness.render();
    harness.keyboard_type_chars("tab");
    named(&mut harness, NamedKey::Enter);
    assert_eq!(state(&harness), "a\n\n| ‸ |  |\n| --- | --- |\n|  |  |\n");
    let _ = harness.render();

    // Up from the table, then a heading out of the first block.
    named(&mut harness, NamedKey::ArrowUp);
    named(&mut harness, NamedKey::Home);
    harness.keyboard_type_chars("/h2");
    named(&mut harness, NamedKey::Tab);
    assert!(state(&harness).starts_with("## ‸a\n"), "{}", state(&harness));
}

#[test]
fn the_hosts_highlighter_colors_code() {
    use folio_editor::{Highlighter, Token};
    use folio_masonry::Style;

    /// Knows one keyword of one language.
    struct Tiny;
    impl Highlighter for Tiny {
        fn highlight(&self, info: &str, code: &str) -> Vec<(std::ops::Range<usize>, Token)> {
            let mut tokens = vec![(900..901, Token::Number)];
            if info == "rust" {
                tokens.extend(code.match_indices("fn").map(|(at, _)| (at..at + 2, Token::Keyword)));
            }
            tokens
        }
    }
    let view = FolioView::new(open("text\n\n```rust\nfn a() {}\nfn b() {}\n```\n\n```\nfn c\n```"), None);
    let view = NewWidget::new(view.with_highlighter(Tiny));
    let mut harness = TestHarness::create_with_size(default_property_set(), view, Size::new(500.0, 400.0));
    let _ = harness.render();
    let root = harness.root_widget();
    let styles = root.shown_styles();
    let keywords = |index: usize| {
        styles[index].iter().filter(|(_, style)| *style == Style::Code(Token::Keyword)).count()
    };
    // Two in the Rust block, none in the block without a language, and the
    // range outside the code is ignored.
    assert_eq!((keywords(0), keywords(1), keywords(2)), (0, 2, 0));
}

#[test]
fn the_hosts_checker_runs_on_what_is_on_the_screen() {
    use folio_editor::{Checker, Finding, Segment, Severity};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Flags `teh` and counts how often it is asked.
    struct Speller(Arc<AtomicUsize>);
    impl Checker for Speller {
        fn check(&self, segment: &Segment) -> Vec<Finding> {
            self.0.fetch_add(1, Ordering::Relaxed);
            segment
                .text
                .match_indices("teh")
                .map(|(at, _)| Finding {
                    range: at as u32..at as u32 + 3,
                    severity: Severity::Warning,
                    message: "Did you mean the?".to_owned(),
                    fixes: vec!["the".to_owned()],
                    source: "speller".to_owned(),
                })
                .collect()
        }
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let view = FolioView::new(open("teh first\n\nsecond\n\n```\nteh code\n```"), None);
    let view = NewWidget::new(view.with_checker(Speller(calls.clone())));
    let mut harness = TestHarness::create_with_size(default_property_set(), view, Size::new(500.0, 400.0));
    let root = harness.root_id();
    harness.focus_on(Some(root));
    let _ = harness.render();
    assert_eq!(calls.load(Ordering::Relaxed), 2, "two blocks of prose, the code is not asked about");
    assert_eq!(harness.root_widget().editor().diagnostics().len(), 1);

    // Moving the caret checks nothing. Typing checks the one block again.
    named(&mut harness, NamedKey::ArrowRight);
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    harness.keyboard_type_chars("x");
    assert_eq!(calls.load(Ordering::Relaxed), 3);
    assert!(harness.root_widget().editor().diagnostics().is_empty(), "txeh is not flagged");
    named(&mut harness, NamedKey::Backspace);
    let _ = harness.render();

    // Ctrl+. takes the fix of the finding at the caret.
    press(&mut harness, Key::Character(".".into()), Modifiers::CONTROL);
    assert_eq!(state(&harness), "the| first\n\nsecond\n\n```\nteh code\n```\n");
}

#[test]
fn a_table_is_a_grid_of_cells() {
    let mut harness = harness("| one | two |\n| --- | --- |\n| three | four |\n\nafter");
    assert_eq!(shown(&harness), ["one", "two", "three", "four", "after"]);
    assert_eq!(state(&harness), "| ‸one | two |\n| --- | --- |\n| three | four |\n\nafter\n");
    // Down goes to the cell below, not to the next cell of the row.
    named(&mut harness, NamedKey::ArrowDown);
    assert_eq!(state(&harness), "| one | two |\n| --- | --- |\n| ‸three | four |\n\nafter\n");
    named(&mut harness, NamedKey::Tab);
    assert_eq!(state(&harness), "| one | two |\n| --- | --- |\n| three | four‸ |\n\nafter\n");
    named(&mut harness, NamedKey::ArrowUp);
    assert_eq!(state(&harness), "| one | two‸ |\n| --- | --- |\n| three | four |\n\nafter\n");
    // A click lands in the cell under it.
    harness.mouse_move(Point::new(450.0, 100.0));
    harness.mouse_button_press(PointerButton::Primary);
    harness.mouse_button_release(PointerButton::Primary);
    assert_eq!(state(&harness), "| one | two |\n| --- | --- |\n| three | four‸ |\n\nafter\n");
    // A cell that wraps makes its row taller and moves what is below.
    harness.keyboard_type_chars(
        &" and a lot more text so that this cell has to wrap onto another line".repeat(2),
    );
    let _ = harness.render();
    named(&mut harness, NamedKey::ArrowDown);
    named(&mut harness, NamedKey::ArrowDown);
    named(&mut harness, NamedKey::ArrowDown);
    harness.keyboard_type_chars("x");
    assert!(state(&harness).ends_with("\n\nafterx‸\n"), "{}", state(&harness));
    let image = harness.render();
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/folio-table.png");
    image.save(out).unwrap();
}

/// The handles next to a table open a menu for a row or a column.
#[test]
fn table_handles_open_a_menu() {
    use folio_editor::{TableAction, TableAxis};

    let mut harness = harness("before\n\n| one | two |\n| --- | --- |\n| three | four |\n\nafter");
    // No handles while neither the caret nor the pointer is at the table.
    assert!(harness.root_widget().table_handle_rects().is_empty());
    let click = |harness: &mut TestHarness<FolioView>, point: Point| {
        harness.mouse_move(point);
        harness.mouse_button_press(PointerButton::Primary);
        harness.mouse_button_release(PointerButton::Primary);
    };
    let handle = |harness: &TestHarness<FolioView>, axis: TableAxis, index: usize| {
        let rects = harness.root_widget().table_handle_rects();
        rects.into_iter().find(|(a, i, _)| (*a, *i) == (axis, index)).expect("the handle is shown").2.center()
    };

    // The pointer over the table shows them: two rows and two columns.
    harness.mouse_move(Point::new(100.0, 90.0));
    assert_eq!(harness.root_widget().table_handle_rects().len(), 4);

    // The handle of the second column: the caret goes there and the menu
    // opens.
    let second = handle(&harness, TableAxis::Column, 1);
    click(&mut harness, second);
    assert_eq!(state(&harness), "before\n\n| one | two‸ |\n| --- | --- |\n| three | four |\n\nafter\n");
    assert_eq!(harness.root_widget().table_menu().axis(), Some(TableAxis::Column));
    assert_eq!(harness.root_widget().table_menu().items()[0], TableAction::InsertColumnLeft);
    let image = harness.render();
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/folio-table-menu.png");
    image.save(out).unwrap();

    // Keys walk the menu and Enter runs the item.
    for _ in 0..5 {
        named(&mut harness, NamedKey::ArrowDown);
    }
    assert_eq!(harness.root_widget().table_menu().items()[5], TableAction::AlignRight);
    named(&mut harness, NamedKey::Enter);
    assert!(!harness.root_widget().table_menu().is_open());
    assert_eq!(state(&harness), "before\n\n| one | two‸ |\n| --- | ---: |\n| three | four |\n\nafter\n");
    let _ = harness.render();

    // A row handle, and a click on an item of its menu: the second one,
    // a row below.
    let row = handle(&harness, TableAxis::Row, 1);
    click(&mut harness, row);
    assert_eq!(harness.root_widget().table_menu().axis(), Some(TableAxis::Row));
    assert_eq!(harness.root_widget().table_menu().items()[1], TableAction::InsertRowBelow);
    click(&mut harness, row + masonry::kurbo::Vec2::new(40.0, 14.0 + 26.0 + 30.0));
    assert_eq!(
        state(&harness),
        "before\n\n| one | two |\n| --- | ---: |\n| three | four |\n|  | ‸ |\n\nafter\n"
    );

    // Escape closes the menu, and so does a click elsewhere, which then
    // means what it always means.
    let row = handle(&harness, TableAxis::Row, 0);
    click(&mut harness, row);
    assert!(harness.root_widget().table_menu().is_open());
    named(&mut harness, NamedKey::Escape);
    assert!(!harness.root_widget().table_menu().is_open());
    click(&mut harness, row);
    click(&mut harness, Point::new(60.0, 44.0));
    assert!(!harness.root_widget().table_menu().is_open());
    assert!(state(&harness).starts_with("befo"), "{}", state(&harness));
    let _ = harness.render();
}

/// Up in the first row of a table that opens the document and Down in the
/// last row of one that closes it make a line to write on.
#[test]
fn arrows_leave_a_table_at_the_edge_of_the_document() {
    const TABLE: &str = "| one | two |\n| --- | --- |\n| three | four |\n";
    let mut harness = harness(TABLE);
    named(&mut harness, NamedKey::Tab);
    named(&mut harness, NamedKey::ArrowUp);
    assert_eq!(state(&harness), format!("‸\n\n{TABLE}"));
    // Delete takes the line back.
    named(&mut harness, NamedKey::Delete);
    assert_eq!(state(&harness), "| ‸one | two |\n| --- | --- |\n| three | four |\n");

    named(&mut harness, NamedKey::ArrowDown);
    named(&mut harness, NamedKey::ArrowDown);
    assert_eq!(state(&harness), format!("{TABLE}\n‸\n"));
    // Inside the table and between blocks the arrows only move.
    named(&mut harness, NamedKey::ArrowUp);
    named(&mut harness, NamedKey::ArrowUp);
    named(&mut harness, NamedKey::ArrowDown);
    named(&mut harness, NamedKey::ArrowDown);
    named(&mut harness, NamedKey::ArrowDown);
    assert_eq!(state(&harness), format!("{TABLE}\n‸\n"));
}

/// A selection shows a toolbar, and the link popover takes an address.
#[test]
fn a_selection_has_a_toolbar() {
    use folio_editor::ToolbarItem;

    let mut harness = harness("some plain words");
    assert!(harness.root_widget().toolbar_rects().is_empty());
    // Select the first word.
    press(&mut harness, Key::Named(NamedKey::ArrowRight), Modifiers::CONTROL | Modifiers::SHIFT);
    assert_eq!(state(&harness), "«some| plain words\n");
    let click = |harness: &mut TestHarness<FolioView>, item: ToolbarItem| {
        let rects = harness.root_widget().toolbar_rects();
        let (_, rect) = rects.into_iter().find(|(other, _)| *other == item).expect("the toolbar is shown");
        harness.mouse_move(rect.center());
        harness.mouse_button_press(PointerButton::Primary);
        harness.mouse_button_release(PointerButton::Primary);
    };
    assert_eq!(harness.root_widget().toolbar_rects().len(), 5);
    let image = harness.render();
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/folio-toolbar.png");
    image.save(out).unwrap();

    // A button changes the selection and leaves it selected. The
    // markers that show now push the text along, and the toolbar stays
    // where it is, under the pointer.
    click(&mut harness, ToolbarItem::Bold);
    assert_eq!(state(&harness), "**«some|** plain words\n");
    click(&mut harness, ToolbarItem::Italic);
    click(&mut harness, ToolbarItem::Bold);
    assert_eq!(state(&harness), "*«some|* plain words\n");

    // The link button opens the popover, which takes the keys.
    click(&mut harness, ToolbarItem::Link);
    assert!(harness.root_widget().link_popover().is_open());
    assert!(harness.root_widget().toolbar_rects().is_empty(), "the popover stands in its place");
    harness.keyboard_type_chars("https://a.bc");
    named(&mut harness, NamedKey::Backspace);
    let image = harness.render();
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/folio-link.png");
    image.save(out).unwrap();
    named(&mut harness, NamedKey::Enter);
    assert!(!harness.root_widget().link_popover().is_open());
    assert_eq!(state(&harness), "[*«some|*](https://a.b) plain words\n");

    // Ctrl+K with the caret in the link: the address is there to change,
    // and Delete takes the link away.
    named(&mut harness, NamedKey::ArrowLeft);
    press(&mut harness, Key::Character("k".into()), Modifiers::CONTROL);
    assert_eq!(harness.root_widget().link_popover().href, "https://a.b");
    named(&mut harness, NamedKey::Escape);
    assert_eq!(state(&harness), "[*|some*](https://a.b) plain words\n");
    press(&mut harness, Key::Character("k".into()), Modifiers::CONTROL);
    named(&mut harness, NamedKey::Delete);
    assert_eq!(state(&harness), "*|some* plain words\n");

    // Where there is nothing to link, Ctrl+K does nothing.
    named(&mut harness, NamedKey::End);
    press(&mut harness, Key::Character("k".into()), Modifiers::CONTROL);
    assert!(!harness.root_widget().link_popover().is_open());
    let _ = harness.render();
}

/// The handle of a block moves it by a drag and selects it by a click.
#[test]
fn a_block_is_dragged_by_its_handle() {
    let mut harness = harness("one\n\ntwo\n\n- three\n  - four\n\nfive");
    assert!(harness.root_widget().block_handle_rect().is_none());
    // The pointer over a block shows its handle.
    let hover = |harness: &mut TestHarness<FolioView>, y: f64| {
        harness.mouse_move(Point::new(200.0, y));
        harness.root_widget().block_handle_rect().expect("the block under the pointer has a handle")
    };
    let first = hover(&mut harness, 44.0);
    let second = hover(&mut harness, 80.0);
    assert!(second.y0 > first.y1);

    // Drag the first block to below the last one.
    let first = hover(&mut harness, 44.0);
    harness.mouse_move(first.center());
    harness.mouse_button_press(PointerButton::Primary);
    harness.mouse_move(Point::new(60.0, 120.0));
    let image = harness.render();
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/folio-drag.png");
    image.save(out).unwrap();
    harness.mouse_move(Point::new(60.0, 400.0));
    harness.mouse_button_release(PointerButton::Primary);
    assert_eq!(state(&harness), "two\n\n- three\n  - four\n\nfive\n\n|one\n");
    // One undo puts it back.
    press(&mut harness, Key::Character("z".into()), Modifiers::CONTROL);
    assert_eq!(state(&harness), "|one\n\ntwo\n\n- three\n  - four\n\nfive\n");

    // A list item takes its children along, here to the top.
    let item = hover(&mut harness, 116.0);
    harness.mouse_move(item.center());
    harness.mouse_button_press(PointerButton::Primary);
    harness.mouse_move(Point::new(60.0, 20.0));
    harness.mouse_button_release(PointerButton::Primary);
    assert_eq!(state(&harness), "- three\n  - four\n\n|one\n\ntwo\n\nfive\n");

    // A press and a release without a move select the block.
    let two = hover(&mut harness, 152.0);
    harness.mouse_move(two.center());
    harness.mouse_button_press(PointerButton::Primary);
    harness.mouse_button_release(PointerButton::Primary);
    assert_eq!(state(&harness), "- three\n  - four\n\none\n\n«two|\n\nfive\n");
    let _ = harness.render();
}

/// The host hands over pixels, and an image in a note shows them.
#[test]
fn images_show_their_pictures() {
    use std::cell::RefCell;
    use std::sync::Arc;

    use folio_editor::{Assets, Picture};

    /// Two pictures, a small one and one wider than the window, and a
    /// record of what was stored.
    struct Files {
        small: Picture,
        wide: Picture,
        stored: RefCell<Vec<String>>,
    }
    impl Assets for Files {
        fn picture(&self, src: &str) -> Option<Picture> {
            match src {
                "small.png" | "kept/new.png" => Some(self.small.clone()),
                "wide.png" => Some(self.wide.clone()),
                _ => None,
            }
        }

        fn store(&self, name: &str, _: &[u8]) -> Option<String> {
            self.stored.borrow_mut().push(name.to_owned());
            Some(format!("kept/{name}"))
        }
    }
    let solid = |width: u32, height: u32, color: [u8; 4]| Picture {
        width,
        height,
        rgba: Arc::new(color.repeat((width * height) as usize)),
    };
    let files = Files {
        small: solid(60, 40, [220, 40, 40, 255]),
        wide: solid(2000, 500, [40, 90, 220, 255]),
        stored: RefCell::default(),
    };
    let note = "first\n\nsee ![a dot](small.png) here\n\n![wide](wide.png)\n\n![gone](missing.png)";
    let view = NewWidget::new(FolioView::new(open(note), None).with_assets(files));
    let mut harness = TestHarness::create_with_size(default_property_set(), view, Size::new(500.0, 400.0));
    let root = harness.root_id();
    harness.focus_on(Some(root));
    let image = harness.render();
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/folio-images.png");
    image.save(out).unwrap();

    // The small picture stands in the sentence at its own size. The wide
    // one is as wide as the text and keeps its shape. An image the host
    // has no picture for stays a label.
    let rects = harness.root_widget().picture_rects();
    assert_eq!(rects.len(), 2);
    assert_eq!((rects[0].width(), rects[0].height()), (60.0, 40.0));
    assert!(rects[1].width() < 450.0 && rects[1].width() > 400.0, "{:?}", rects[1]);
    assert!((rects[1].width() / rects[1].height() - 4.0).abs() < 0.05);
    assert!(rects[0].y1 <= rects[1].y0, "what is below moved down");
    let texts = shown(&harness);
    assert_eq!(texts[1], "see \u{2060} here");
    assert_eq!(texts[3], "gone");

    // With the caret next to the image its source shows, and the picture
    // stays.
    named(&mut harness, NamedKey::ArrowDown);
    for _ in 0..4 {
        named(&mut harness, NamedKey::ArrowRight);
    }
    let _ = harness.render();
    assert_eq!(shown(&harness)[1], "see ![a dot](small.png) here");
    assert_eq!(harness.root_widget().picture_rects().len(), 2);
    // The source can be edited where it stands, and the picture follows.
    named(&mut harness, NamedKey::ArrowRight);
    named(&mut harness, NamedKey::ArrowRight);
    named(&mut harness, NamedKey::Delete);
    let _ = harness.render();
    assert_eq!(shown(&harness)[1], "see ![ dot](small.png) here");
    assert_eq!(harness.root_widget().picture_rects().len(), 2);
}

/// Formulas show the picture the host draws, in a line and on their own.
#[test]
fn formulas_show_their_pictures() {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::Arc;

    use folio_editor::{Formula, MathRenderer, Picture};

    /// Draws a formula as a bar, ten units wide for each character, at
    /// twice the size. A formula with `\bad` in it fails.
    struct Bars(Rc<Cell<usize>>);
    impl MathRenderer for Bars {
        fn render(&self, latex: &str, display: bool, size: f32, _: f32) -> Result<Formula, String> {
            self.0.set(self.0.get() + 1);
            if latex.contains("\\bad") {
                return Err("unknown command: bad".to_owned());
            }
            let (width, height) = (latex.len() as u32 * 20, if display { 80 } else { size as u32 * 2 });
            let rgba = Arc::new([30, 30, 30, 255].repeat((width * height) as usize));
            // A quarter of a formula in a line hangs below the line.
            let descent = if display { 0.0 } else { height as f32 / 4.0 };
            Ok(Formula { picture: Picture { width, height, rgba }, scale: 2.0, descent })
        }
    }
    let calls = Rc::new(Cell::new(0));
    let note = "so $x^2$ and $\\bad$ are\n\n$$\na + b\n$$\n\n$$\n\\bad\n$$\n\nend";
    let view = NewWidget::new(FolioView::new(open(note), None).with_math(Bars(calls.clone())));
    let mut harness = TestHarness::create_with_size(default_property_set(), view, Size::new(500.0, 400.0));
    let root = harness.root_id();
    harness.focus_on(Some(root));
    // The caret goes to the end of the document, away from every formula.
    for _ in 0..6 {
        named(&mut harness, NamedKey::ArrowDown);
    }
    let image = harness.render();
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/folio-math.png");
    image.save(out).unwrap();
    assert!(
        state(&harness).ends_with("|end\n") || state(&harness).ends_with("end|\n"),
        "{}",
        state(&harness)
    );

    // The one in the line is 30 wide, half its pixels. The block is in
    // the middle of its line. What failed shows its source and the reason.
    let rects = harness.root_widget().picture_rects();
    assert_eq!(rects.len(), 2, "{:?}", shown(&harness));
    assert_eq!((rects[0].width(), rects[0].height()), (30.0, 16.0));
    // A quarter of it is below the line of the text, which the words
    // around it stand on.
    let line_height = 24.0;
    assert!(rects[0].y1 > 32.0 + line_height - 8.0, "{:?}", rects[0]);
    assert_eq!((rects[1].width(), rects[1].height()), (50.0, 40.0));
    let middle = (rects[1].x0 + rects[1].x1) / 2.0;
    assert!((middle - 250.0).abs() < 30.0, "{:?}", rects[1]);
    let texts = shown(&harness);
    assert_eq!(texts[0], "so \u{2060} and \\bad are");
    assert_eq!(texts[1], "\u{2060}");
    assert_eq!(texts[2], "\\bad\nunknown command: bad");

    // A formula is drawn once and then kept.
    let drawn = calls.get();
    let _ = harness.render();
    named(&mut harness, NamedKey::ArrowLeft);
    let _ = harness.render();
    assert_eq!(calls.get(), drawn);

    // With the caret in the block its source shows, with the picture
    // below, and typing changes both.
    let in_formula = |harness: &TestHarness<FolioView>| {
        state(harness).lines().any(|line| line.contains('|') && line.contains("a +"))
    };
    for _ in 0..6 {
        if !in_formula(&harness) {
            named(&mut harness, NamedKey::ArrowUp);
        }
    }
    let _ = harness.render();
    let texts = shown(&harness);
    assert_eq!(texts[1], "$$\na + b\n$$\n\u{2060}", "{}", state(&harness));
    named(&mut harness, NamedKey::End);
    harness.keyboard_type_chars("+c");
    let _ = harness.render();
    assert!(state(&harness).contains("$$\na + b+c|\n$$"), "{}", state(&harness));
    let rects = harness.root_widget().picture_rects();
    assert_eq!(rects[1].width(), 70.0);
}

/// A file that another program wrote is taken in at the next key or
/// click, unless there is something unsaved.
#[test]
fn a_file_changed_on_disk_is_taken_in() {
    use std::time::{Duration, SystemTime};

    let dir = std::env::temp_dir().join(format!("folio-disk-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("note.md");
    // Write the file as another program would, each time a bit later.
    let mut later = 0;
    let mut write = |text: &str| {
        later += 10;
        std::fs::write(&path, text).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(later)).unwrap();
    };
    write("one\n\ntwo\n\nthree\n");
    let view = NewWidget::new(FolioView::new(open("one\n\ntwo\n\nthree\n"), Some(path.clone())));
    let mut harness = TestHarness::create_with_size(default_property_set(), view, Size::new(500.0, 300.0));
    let root = harness.root_id();
    harness.focus_on(Some(root));
    named(&mut harness, NamedKey::ArrowDown);
    named(&mut harness, NamedKey::End);
    assert_eq!(state(&harness), "one\n\ntwo|\n\nthree\n");

    // The caret stays in its block, and the next key lands in the file
    // as it is now.
    write("zero\n\none\n\ntwo and more\n\nthree\n");
    harness.keyboard_type_chars("!");
    assert_eq!(state(&harness), "zero\n\none\n\ntwo!| and more\n\nthree\n");

    // With that change unsaved, the document stays as it is.
    write("something else\n");
    harness.keyboard_type_chars("?");
    assert_eq!(state(&harness), "zero\n\none\n\ntwo!?| and more\n\nthree\n");
    // Saving writes it over the file, and after that the file is
    // followed again.
    press(&mut harness, Key::Character("s".into()), Modifiers::CONTROL);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "zero\n\none\n\ntwo!? and more\n\nthree\n");
    write("zero\n\ntwo!? and more\n");
    named(&mut harness, NamedKey::ArrowLeft);
    assert_eq!(state(&harness), "zero\n\ntwo!|? and more\n");
    let _ = harness.render();

    std::fs::remove_dir_all(&dir).unwrap();
}

/// Two views share a document: each hands its changes to the host, and
/// the host carries them to the other.
#[test]
fn two_views_share_a_document() {
    use folio_masonry::{FolioAction, open_replica};

    let new = |editor| {
        let view = NewWidget::new(FolioView::new(editor, None).with_sharing());
        let mut harness =
            TestHarness::create_with_size(default_property_set(), view, Size::new(500.0, 300.0));
        let root = harness.root_id();
        harness.focus_on(Some(root));
        harness
    };
    // The updates a view has for the other one.
    let updates = |harness: &mut TestHarness<FolioView>| {
        let mut updates = Vec::new();
        while let Some((action, _)) = harness.pop_action::<FolioAction>() {
            if let FolioAction::Update(update) = action {
                updates.push(update);
            }
        }
        updates
    };
    let carry = |from: &mut TestHarness<FolioView>, to: &mut TestHarness<FolioView>| {
        let sent = updates(from);
        for update in &sent {
            to.edit_root_widget(|mut view| FolioView::apply_update(&mut view, update));
        }
        sent.len()
    };

    let mut left = new(open("# Shared\n\nfirst"));
    // The other one starts with nothing and gets the whole document.
    let mut right = new(open_replica(folio_markdown::Syntax::standard()));
    let whole = left.root_widget().editor().doc().encode_update(None).unwrap();
    right.edit_root_widget(|mut view| FolioView::apply_update(&mut view, &whole));
    let _ = right.render();
    assert_eq!(state(&right), "# |Shared\n\nfirst\n");

    // Typing on one side shows on the other, and nothing comes back.
    named(&mut left, NamedKey::ArrowDown);
    named(&mut left, NamedKey::End);
    left.keyboard_type_chars(" line");
    assert!(carry(&mut left, &mut right) > 0);
    assert_eq!(state(&right), "# |Shared\n\nfirst line\n");
    assert_eq!(carry(&mut right, &mut left), 0, "what came from the other side is not sent back");

    // Both type at once, each at its own place, and both end up with
    // the same text.
    right.keyboard_type_chars("Our ");
    left.keyboard_type_chars("!");
    named(&mut left, NamedKey::Enter);
    left.keyboard_type_chars("second");
    carry(&mut left, &mut right);
    carry(&mut right, &mut left);
    let _ = (left.render(), right.render());
    assert_eq!(state(&left), "# Our Shared\n\nfirst line!\n\nsecond|\n");
    assert_eq!(state(&right), "# Our |Shared\n\nfirst line!\n\nsecond\n");

    // Undo on one side takes back only what that side did.
    press(&mut right, Key::Character("z".into()), Modifiers::CONTROL);
    carry(&mut right, &mut left);
    assert_eq!(state(&left), "# Shared\n\nfirst line!\n\nsecond|\n");
}

/// Taking text away is a change to save, as much as adding some.
#[test]
fn deleting_marks_the_document_unsaved() {
    use folio_masonry::FolioAction;

    let mut harness = harness("some text");
    named(&mut harness, NamedKey::End);
    while harness.pop_action::<FolioAction>().is_some() {}
    named(&mut harness, NamedKey::Backspace);
    let said = harness.pop_action::<FolioAction>().map(|(action, _)| action);
    assert_eq!(said, Some(FolioAction::Status { unsaved: true, message: None }));
}

/// A selection that ends at the edge of a block covers the markers that
/// stand there, and the mouse does not undo what the toolbar is for.
#[test]
fn a_selection_reaches_the_markers_at_its_edge() {
    use folio_editor::ToolbarItem;

    let mut harness = harness("<https://a.b/c>\n\nsecond block");
    // From the end of the second block up to the start of the first.
    named(&mut harness, NamedKey::ArrowDown);
    named(&mut harness, NamedKey::End);
    press(&mut harness, Key::Named(NamedKey::ArrowUp), Modifiers::SHIFT);
    press(&mut harness, Key::Named(NamedKey::Home), Modifiers::SHIFT);
    assert!(state(&harness).ends_with("second block«\n"), "{}", state(&harness));
    assert_eq!(shown(&harness)[0], "<https://a.b/c>", "the caret is at the link, so its markers show");
    let image = harness.render();
    // Right at the left edge of the text, where the `<` stands, the
    // ground is the blue of a selection.
    let pixel = image.get_pixel(33, 36).0;
    assert!(pixel[2] > 240 && pixel[0] < 215, "{pixel:?}");

    // A press on a button of the toolbar, with the pointer moving a
    // little before it lets go, leaves the selection as it is.
    let mut harness = self::harness("some plain words");
    press(&mut harness, Key::Named(NamedKey::ArrowRight), Modifiers::CONTROL | Modifiers::SHIFT);
    let button = |harness: &TestHarness<FolioView>, item: ToolbarItem| {
        let rects = harness.root_widget().toolbar_rects();
        rects.into_iter().find(|(other, _)| *other == item).expect("the toolbar is shown").1.center()
    };
    let bold = button(&harness, ToolbarItem::Bold);
    harness.mouse_move(bold);
    harness.mouse_button_press(PointerButton::Primary);
    harness.mouse_move(bold + masonry::kurbo::Vec2::new(3.0, 2.0));
    harness.mouse_button_release(PointerButton::Primary);
    assert_eq!(state(&harness), "**«some|** plain words\n");

    // The link popover stays open under a click, and closes with one
    // next to it. The selection is the same after both.
    let link = button(&harness, ToolbarItem::Link);
    harness.mouse_move(link);
    harness.mouse_button_press(PointerButton::Primary);
    harness.mouse_move(link + masonry::kurbo::Vec2::new(2.0, 2.0));
    harness.mouse_button_release(PointerButton::Primary);
    let panel = harness.root_widget().link_popover_rect().expect("the popover is open");
    harness.mouse_move(panel.center());
    harness.mouse_button_press(PointerButton::Primary);
    harness.mouse_move(panel.center() + masonry::kurbo::Vec2::new(30.0, 0.0));
    harness.mouse_button_release(PointerButton::Primary);
    assert!(harness.root_widget().link_popover().is_open());
    harness.keyboard_type_chars("https://a.b");
    named(&mut harness, NamedKey::Enter);
    assert_eq!(state(&harness), "[**«some|**](https://a.b) plain words\n");
    press(&mut harness, Key::Character("k".into()), Modifiers::CONTROL);
    harness.mouse_move(Point::new(400.0, 250.0));
    harness.mouse_button_press(PointerButton::Primary);
    harness.mouse_button_release(PointerButton::Primary);
    assert!(!harness.root_widget().link_popover().is_open());
    assert_eq!(state(&harness), "[**«some|**](https://a.b) plain words\n");
}

/// The completion menu takes the mouse: the item under the pointer is
/// marked, a click picks it and the wheel walks the list.
#[test]
fn the_completion_menu_takes_the_mouse() {
    let mut harness = harness("text\n\n<br>");
    named(&mut harness, NamedKey::ArrowDown);
    harness.keyboard_type_chars("/");
    let _ = harness.render();
    let (panel, row) = harness.root_widget().menu_rect().expect("the menu is open");
    // The place of the item with this number, counted from the top of
    // what the menu shows.
    let item = |number: f64| Point::new(panel.x0 + 40.0, panel.y0 + 4.0 + row * (number + 0.5));

    // The pointer marks what it is over, and the list stays put.
    harness.mouse_move(item(3.0));
    assert_eq!(harness.root_widget().menu().highlight(), 3);
    harness.mouse_move(item(7.0));
    assert_eq!(harness.root_widget().menu().highlight(), 7);
    harness.mouse_move(item(0.0));
    assert_eq!(harness.root_widget().menu().highlight(), 0);
    // The wheel goes down the list, past what was shown at first.
    for _ in 0..9 {
        harness.mouse_wheel(masonry::kurbo::Vec2::new(0.0, -40.0));
    }
    assert_eq!(harness.root_widget().menu().highlight(), 9);
    assert_eq!(harness.root_widget().menu().items()[9].label, "Math block");
    let _ = harness.render();
    // The list moved by two, so the item under the pointer is the third.
    harness.mouse_move(item(1.0));
    assert_eq!(
        harness.root_widget().menu().items()[harness.root_widget().menu().highlight()].label,
        "Heading 3"
    );

    // A click picks the item under it.
    harness.mouse_move(item(2.0));
    harness.mouse_button_press(PointerButton::Primary);
    harness.mouse_button_release(PointerButton::Primary);
    assert!(!harness.root_widget().menu().is_open());
    assert_eq!(state(&harness), "text\n\n- |\n");

    // A click in the text closes the menu and puts the caret there.
    harness.keyboard_type_chars("[[");
    assert!(harness.root_widget().menu_rect().is_none(), "nothing to offer without a host");
    named(&mut harness, NamedKey::Backspace);
    named(&mut harness, NamedKey::Backspace);
    named(&mut harness, NamedKey::Backspace);
    harness.keyboard_type_chars("/h");
    assert!(harness.root_widget().menu().is_open());
    harness.mouse_move(Point::new(60.0, 44.0));
    harness.mouse_button_press(PointerButton::Primary);
    harness.mouse_button_release(PointerButton::Primary);
    assert!(!harness.root_widget().menu().is_open());
    assert!(state(&harness).lines().next().is_some_and(|line| line.contains('|')), "{}", state(&harness));
}

/// The toolbar stays under the pointer while its buttons are used, though
/// the markers that show push the text and the caret along.
#[test]
fn the_toolbar_stays_put_while_it_is_used() {
    use folio_editor::ToolbarItem;

    let mut harness = harness("one two three four five six");
    for _ in 0..4 {
        press(&mut harness, Key::Named(NamedKey::ArrowRight), Modifiers::CONTROL);
    }
    named(&mut harness, NamedKey::ArrowRight);
    press(&mut harness, Key::Named(NamedKey::ArrowRight), Modifiers::CONTROL | Modifiers::SHIFT);
    assert_eq!(state(&harness), "one two three four «five| six\n");
    let before = harness.root_widget().toolbar_rects();
    let click = |harness: &mut TestHarness<FolioView>, item: ToolbarItem| {
        let rects = harness.root_widget().toolbar_rects();
        let (_, rect) = rects.into_iter().find(|(other, _)| *other == item).expect("the toolbar is shown");
        harness.mouse_move(rect.center());
        harness.mouse_button_press(PointerButton::Primary);
        harness.mouse_button_release(PointerButton::Primary);
    };
    click(&mut harness, ToolbarItem::Bold);
    click(&mut harness, ToolbarItem::Italic);
    let _ = harness.render();
    assert_eq!(shown(&harness)[0], "one two three four ***five*** six");
    assert_eq!(harness.root_widget().toolbar_rects(), before);
    // A second click on the same spot takes the mark off again, which is
    // only possible because the button is still there.
    click(&mut harness, ToolbarItem::Italic);
    assert_eq!(state(&harness), "one two three four **«five|** six\n");
    assert_eq!(harness.root_widget().toolbar_rects(), before);

    // A key lets the toolbar go back to the caret, which has moved.
    press(&mut harness, Key::Named(NamedKey::ArrowLeft), Modifiers::SHIFT);
    press(&mut harness, Key::Named(NamedKey::ArrowRight), Modifiers::SHIFT);
    let _ = harness.render();
    let after = harness.root_widget().toolbar_rects();
    assert!(after[0].1.x0 > before[0].1.x0 + 5.0, "{:?} and {:?}", after[0], before[0]);
}

/// A soft keyboard that only notes what it is told.
#[derive(Clone, Default)]
struct Board {
    told: std::rc::Rc<std::cell::RefCell<Vec<folio_editor::InputState>>>,
    shown: std::rc::Rc<std::cell::Cell<bool>>,
}

impl folio_editor::SoftKeyboard for Board {
    fn update(&self, state: &folio_editor::InputState) {
        self.told.borrow_mut().push(state.clone());
    }

    fn show(&self, visible: bool) {
        self.shown.set(visible);
    }
}

/// A keyboard that edits the text itself: what it sends goes into the
/// document, and it hears of every text it did not make.
#[test]
fn a_soft_keyboard_edits_the_block_under_the_caret() {
    use folio_editor::{BufferSelection, InputState};
    use folio_masonry::{KeyboardInput, SoftKey};

    let board = Board::default();
    let view = FolioView::new(open("one\n\ntwo"), None).with_keyboard(board.clone());
    let mut harness =
        TestHarness::create_with_size(default_property_set(), NewWidget::new(view), Size::new(760.0, 900.0));
    let root = harness.root_id();
    harness.focus_on(Some(root));
    let told = |board: &Board| board.told.borrow_mut().drain(..).map(|state| state.text).collect::<Vec<_>>();
    let send = |harness: &mut TestHarness<FolioView>, input: KeyboardInput| {
        harness.edit_root_widget(|mut view| FolioView::keyboard_input(&mut view, input));
        let _ = harness.render();
    };
    let text = |text: &str, composing: Option<std::ops::Range<usize>>| {
        KeyboardInput::Text(InputState {
            text: text.to_owned(),
            selection: BufferSelection::caret(text.len()),
            composing,
        })
    };

    // A press in the text brings the keyboard up and shows it the block.
    harness.mouse_move(Point::new(700.0, 30.0));
    harness.mouse_button_press(PointerButton::Primary);
    harness.mouse_button_release(PointerButton::Primary);
    assert!(board.shown.get());
    assert_eq!(told(&board), ["one"]);

    // What the keyboard types goes in, and it is not told its own text.
    send(&mut harness, text("onex", Some(3..4)));
    assert_eq!(state(&harness), "onex|\n\ntwo\n");
    assert_eq!(harness.root_widget().composing(), Some(3..4));
    assert_eq!(told(&board), [""; 0]);

    // A line break makes a block, which the keyboard has to hear of.
    send(&mut harness, text("onex\n", None));
    assert_eq!(state(&harness), "onex\n\n|\n\ntwo\n");
    assert_eq!(harness.root_widget().composing(), None);
    assert_eq!(told(&board), [""]);

    // Backspace at the start of a block comes as a key.
    send(&mut harness, KeyboardInput::Key(SoftKey::Backspace));
    assert_eq!(state(&harness), "onex|\n\ntwo\n");
    assert_eq!(told(&board), ["onex"]);

    // So does a key of a real keyboard. Android names Enter by its
    // character.
    harness.keyboard_type_chars("y");
    assert_eq!(told(&board), ["onexy"]);
    press(&mut harness, Key::Character("\n".into()), Modifiers::default());
    assert_eq!(state(&harness), "onexy\n\n|\n\ntwo\n");
    assert_eq!(told(&board), [""]);

    // The link popover takes the keyboard while it is open.
    named(&mut harness, NamedKey::ArrowDown);
    press(&mut harness, Key::Named(NamedKey::End), Modifiers::SHIFT);
    press(&mut harness, Key::Character("k".into()), Modifiers::CONTROL);
    // The block, the block with its selection, then the empty address.
    assert_eq!(told(&board), ["two", "two", ""]);
    send(&mut harness, text("a.b", None));
    send(&mut harness, text("a.c", None));
    assert_eq!(harness.root_widget().link_popover().href, "a.c");
    send(&mut harness, KeyboardInput::Key(SoftKey::Enter));
    assert_eq!(state(&harness), "onexy\n\n<br>\n\n[«two|](a.c)\n");
}

/// One event of a finger at a point, `ms` milliseconds into the test.
fn finger(harness: &mut TestHarness<FolioView>, what: &str, point: Point, ms: u64) {
    use masonry::core::{
        PointerButtonEvent, PointerEvent, PointerInfo, PointerState, PointerType, PointerUpdate,
    };
    use masonry::dpi::PhysicalPosition;

    let pointer =
        PointerInfo { pointer_id: None, persistent_device_id: None, pointer_type: PointerType::Touch };
    let state = PointerState {
        time: ms * 1_000_000,
        position: PhysicalPosition { x: point.x, y: point.y },
        count: 1,
        ..Default::default()
    };
    harness.process_pointer_event(match what {
        "down" => PointerEvent::Down(PointerButtonEvent { button: None, pointer, state }),
        "up" => PointerEvent::Up(PointerButtonEvent { button: None, pointer, state }),
        _ => PointerEvent::Move(PointerUpdate {
            pointer,
            current: state,
            coalesced: vec![],
            predicted: vec![],
        }),
    });
}

/// A finger scrolls where a mouse would select, and a tap is a click.
#[test]
fn a_finger_scrolls_and_taps() {
    let lines: Vec<String> = (0..80).map(|line| format!("line {line}")).collect();
    let board = Board::default();
    let view = FolioView::new(open(&lines.join("\n\n")), None).with_keyboard(board.clone());
    let mut harness =
        TestHarness::create_with_size(default_property_set(), NewWidget::new(view), Size::new(400.0, 600.0));
    let root = harness.root_id();
    harness.focus_on(Some(root));
    let _ = harness.render();
    let top = |harness: &TestHarness<FolioView>| harness.root_widget().scroll();
    assert_eq!(top(&harness), 0.0);

    // A drag moves the document along and selects nothing.
    finger(&mut harness, "down", Point::new(200.0, 500.0), 0);
    for step in 1..=10u32 {
        finger(&mut harness, "move", Point::new(200.0, 500.0 - 30.0 * f64::from(step)), u64::from(step) * 16);
    }
    assert_eq!(top(&harness), 300.0);
    assert!(harness.root_widget().editor().selection().unwrap().is_caret());
    assert!(!board.shown.get(), "a drag is no tap");

    // Let go while moving, and the document glides on and comes to rest.
    finger(&mut harness, "up", Point::new(200.0, 200.0), 170);
    harness.animate_ms(16);
    harness.animate_ms(16);
    let gliding = top(&harness);
    assert!(gliding > 300.0, "it glides on: {gliding}");
    for _ in 0..400 {
        harness.animate_ms(16);
    }
    let rest = top(&harness);
    harness.animate_ms(16);
    assert_eq!(top(&harness), rest);
    assert!(rest > gliding);

    // A finger that comes down stops the glide, and a tap puts the caret
    // there and brings the keyboard up.
    let before = state(&harness);
    finger(&mut harness, "down", Point::new(300.0, 300.0), 9000);
    finger(&mut harness, "up", Point::new(300.0, 300.0), 9050);
    let _ = harness.render();
    assert_ne!(state(&harness), before);
    assert!(harness.root_widget().editor().selection().unwrap().is_caret());
    assert!(board.shown.get());
    assert_eq!(top(&harness), rest, "a tap does not scroll");
}

/// A long press selects a word and gives it handles to drag.
#[test]
fn a_long_press_selects_a_word_with_handles() {
    let mut harness = harness("one two three four\n\nfive six seven");
    let _ = harness.render();
    assert_eq!(harness.root_widget().selection_handle_rects(), None);

    // Find the word under a point by tapping first.
    finger(&mut harness, "down", Point::new(100.0, 45.0), 0);
    harness.animate_ms(200);
    assert!(harness.root_widget().editor().selection().unwrap().is_caret(), "not yet");
    harness.animate_ms(300);
    finger(&mut harness, "move", Point::new(101.0, 45.0), 520);
    finger(&mut harness, "up", Point::new(101.0, 45.0), 540);
    let _ = harness.render();
    let selected = harness.root_widget().editor().selected_markdown();
    assert!(["one", "two", "three"].contains(&selected.as_str()), "a word: {selected:?}");
    let (anchor, head) = harness.root_widget().selection_handle_rects().expect("handles");
    assert!(anchor.x0 < head.x0);

    // The handle at the head, dragged into the next block.
    let grab = head.center();
    finger(&mut harness, "down", grab, 1000);
    finger(&mut harness, "move", Point::new(grab.x + 40.0, grab.y + 50.0), 1100);
    finger(&mut harness, "up", Point::new(grab.x + 40.0, grab.y + 50.0), 1200);
    let _ = harness.render();
    let wider = harness.root_widget().editor().selected_markdown();
    assert!(wider.starts_with(&selected) && wider.contains("five"), "{wider:?}");

    // The handle at the anchor, dragged to the very start.
    let (anchor, _) = harness.root_widget().selection_handle_rects().expect("handles");
    finger(&mut harness, "down", anchor.center(), 2000);
    finger(&mut harness, "move", Point::new(0.0, 40.0), 2100);
    finger(&mut harness, "up", Point::new(0.0, 40.0), 2200);
    let _ = harness.render();
    assert!(harness.root_widget().editor().selected_markdown().starts_with("one two"));

    // Typing replaces the selection, and the handles go.
    harness.keyboard_type_chars("x");
    assert_eq!(harness.root_widget().selection_handle_rects(), None);
}

/// What the system covers stays clear of text.
#[test]
fn the_text_keeps_clear_of_bars_and_keyboard() {
    let lines: Vec<String> = (0..40).map(|line| format!("line {line}")).collect();
    let view = NewWidget::new(FolioView::new(open(&lines.join("\n\n")), None));
    let mut harness = TestHarness::create_with_size(default_property_set(), view, Size::new(400.0, 600.0));
    let root = harness.root_id();
    harness.focus_on(Some(root));
    let _ = harness.render();
    let caret = |harness: &TestHarness<FolioView>| harness.root_widget().caret_rect_on_screen().unwrap();
    let plain = caret(&harness);

    // A bar at the top pushes the text down.
    harness.edit_root_widget(|mut view| FolioView::set_insets(&mut view, 40.0, 0.0));
    let _ = harness.render();
    assert_eq!(caret(&harness).y0, plain.y0 + 40.0);

    // The caret far down stays above the keyboard.
    for _ in 0..12 {
        named(&mut harness, NamedKey::ArrowDown);
    }
    let _ = harness.render();
    let low = caret(&harness);
    assert!(low.y1 > 350.0, "{low:?}");
    harness.edit_root_widget(|mut view| FolioView::set_insets(&mut view, 40.0, 300.0));
    let _ = harness.render();
    let kept = caret(&harness);
    assert!(kept.y1 < 300.0 && kept.y0 > 40.0, "{kept:?}");
}
