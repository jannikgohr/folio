//! The widget driven without a window: keys and clicks go in through
//! Masonry's test harness, and the editor's state comes out as a scenario.

use folio_editor::scenario::show;
use folio_masonry::{FolioView, open};
use masonry::core::keyboard::{Key, KeyState, KeyboardEvent, Modifiers, NamedKey};
use masonry::core::{NewWidget, PointerButton, TextEvent};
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
    named(&mut harness, NamedKey::ArrowUp);
    assert_eq!(state(&harness), "|\n\n```\ncode\n```\n\nlast\n");
    // Up in an ordinary first block does nothing.
    named(&mut harness, NamedKey::ArrowUp);
    assert_eq!(state(&harness), "|\n\n```\ncode\n```\n\nlast\n");
}
