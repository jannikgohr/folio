//! The selection toolbar and the link popover.

use folio_editor::scenario::{load, show};
use folio_editor::{LinkPopover, Tool, ToolState, ToolbarItem};

fn active(scenario: &str) -> Vec<ToolbarItem> {
    load(scenario).toolbar().into_iter().filter(|(_, active)| *active).map(|(item, _)| item).collect()
}

#[test]
fn the_toolbar_follows_the_selection() {
    use ToolbarItem::*;
    // No selection, no toolbar. Code takes no marks, so none there either.
    assert!(load("some |text").toolbar().is_empty());
    assert!(load("```\n«code|\n```").toolbar().is_empty());
    assert!(load("a« |b").toolbar().is_empty(), "only a blank is selected");
    assert_eq!(load("«some| text").toolbar().len(), 5);

    assert_eq!(active("«some| text"), []);
    assert_eq!(active("«**some**| text"), [Bold]);
    assert_eq!(active("***«some|*** text"), [Bold, Italic]);
    assert_eq!(active("**so«me** te|xt"), [], "only a part is bold");
    assert_eq!(active("«[some](https://a.b)| text"), [Link]);
    assert_eq!(active("«~~`a`~~|"), [Strike, Code]);
    // Across blocks, as long as every part has the mark.
    assert_eq!(active("**«a**\n\n- **b|**"), [Bold]);
}

#[test]
fn the_popover_makes_changes_and_removes_links() {
    let mut popover = LinkPopover::default();

    // A selection becomes a link.
    let mut editor = load("see «the site| now");
    assert!(popover.open(&editor));
    assert!(!popover.is_existing());
    assert_eq!(popover.href, "");
    popover.insert("https://a.b/x\n");
    popover.backspace();
    popover.commit(&mut editor).unwrap();
    assert!(!popover.is_open());
    assert_eq!(show(&editor), "see [«the site|](https://a.b/) now\n");
    assert!(editor.undo());
    assert_eq!(show(&editor), "see «the site| now\n");

    // With the caret in a link the popover has its address, and the
    // whole link is changed.
    let mut editor = load("see [the |site](https://a.b \"T\") now");
    assert_eq!(editor.link_href().as_deref(), Some("https://a.b"));
    assert!(popover.open(&editor));
    assert!(popover.is_existing());
    assert_eq!(popover.href, "https://a.b");
    popover.insert("/c");
    popover.commit(&mut editor).unwrap();
    assert_eq!(show(&editor), "see [the |site](https://a.b/c \"T\") now\n");

    // At the end of a link the caret still counts as in it.
    let mut editor = load("[site](https://a.b)| now");
    assert!(popover.open(&editor));
    popover.remove(&mut editor).unwrap();
    assert_eq!(show(&editor), "site| now\n");

    // An empty address takes the link away as well.
    let mut editor = load("«[site](https://a.b) and| more");
    assert!(popover.open(&editor));
    popover.href.clear();
    popover.commit(&mut editor).unwrap();
    assert_eq!(show(&editor), "«site and| more\n");

    // Only the selected part of a link changes.
    let mut editor = load("[one «two|](https://a.b)");
    editor.set_link(Some("https://c.d")).unwrap();
    assert_eq!(show(&editor), "[one ](https://a.b)[«two|](https://c.d)\n");

    // Nothing to link: no selection and no link at the caret.
    let editor = load("plain |text");
    assert!(!popover.open(&editor));
    assert!(editor.link_href().is_none());
    let mut editor = load("```\n«code|\n```");
    assert!(!popover.open(&editor));
    assert!(!editor.set_link(Some("https://a.b")).unwrap());

    // Closing leaves the document alone.
    let mut editor = load("«text|");
    assert!(popover.open(&editor));
    popover.insert("https://a.b");
    popover.close();
    popover.commit(&mut editor).unwrap();
    assert_eq!(show(&editor), "«text|\n");
}

#[test]
fn an_image_goes_in_at_the_caret() {
    use folio_editor::{Assets, Picture};

    struct Keeps(bool);
    impl Assets for Keeps {
        fn picture(&self, _: &str) -> Option<Picture> {
            None
        }

        fn store(&self, name: &str, bytes: &[u8]) -> Option<String> {
            self.0.then(|| format!("assets/{}-{name}", bytes.len()))
        }
    }

    let mut editor = load("see | here");
    editor.insert_image("a b.png", "a [dot]").unwrap();
    assert_eq!(show(&editor), "see ![a \\[dot\\]](<a b.png>)| here\n");
    assert!(editor.undo());

    // A stored file is referred to the way the host says.
    assert!(editor.insert_asset(&Keeps(true), "shot.png", &[1, 2, 3]).unwrap());
    assert_eq!(show(&editor), "see ![](assets/3-shot.png)| here\n");
    assert!(!editor.insert_asset(&Keeps(false), "shot.png", &[]).unwrap());

    // What is selected gives way, and code takes the source as text.
    let mut editor = load("«old| text");
    editor.insert_image("x.png", "").unwrap();
    assert_eq!(show(&editor), "![](x.png)| text\n");
    let mut editor = load("```\n|\n```");
    editor.insert_image("x.png", "").unwrap();
    assert_eq!(show(&editor), "```\n![](x.png)|\n```\n");
}

#[test]
fn a_link_goes_in_at_the_caret() {
    // Its text and address are taken as they are, not as Markdown.
    let mut editor = load("see | here");
    editor.insert_link("files/a b.pdf", "notes *[1]*.pdf").unwrap();
    assert_eq!(show(&editor), "see [notes \\*\\[1\\]*.pdf](<files/a b.pdf>)| here\n");
    assert!(editor.undo());
    assert_eq!(show(&editor), "see | here\n");
}

/// Press a button of the host's toolbar and show the document.
fn press(scenario: &str, tool: Tool) -> String {
    let mut editor = load(scenario);
    assert!(editor.run_tool(tool).unwrap(), "{tool:?} in {scenario:?}");
    assert!(editor.doc().tree().is_valid(editor.doc().schema()));
    let done = show(&editor).trim_end().to_owned();
    // One step for undo.
    assert!(editor.undo());
    assert_eq!(show(&editor).trim_end(), scenario);
    done
}

fn on(scenario: &str) -> Vec<&'static str> {
    let editor = load(scenario);
    Tool::ALL.into_iter().filter(|tool| editor.tool_state(*tool).active).map(Tool::name).collect()
}

fn off(scenario: &str) -> Vec<&'static str> {
    let editor = load(scenario);
    Tool::ALL.into_iter().filter(|tool| !editor.tool_state(*tool).enabled).map(Tool::name).collect()
}

#[test]
fn the_tools_say_what_is_on_and_what_applies() {
    assert_eq!(on("some |text"), ["paragraph"]);
    assert_eq!(on("## a|"), ["heading_2"]);
    assert_eq!(on("- [ ] **b|old**"), ["strong", "task_list"]);
    assert_eq!(on("1. a|"), ["numbered_list"]);
    assert_eq!(on("- a|"), ["bullet_list"]);
    assert_eq!(on("«**a**| [b](https://c.d)"), ["strong", "paragraph"]);
    assert_eq!(on("[b|](https://c.d)"), ["link", "paragraph"]);
    assert_eq!(on("```mermaid\n|\n```"), ["diagram"]);
    assert_eq!(on("$$\n|x\n$$"), ["math_block"]);
    // Only all of a selection has a mark or a link.
    assert_eq!(on("«[b](https://c.d) c|"), ["paragraph"]);
    // Inside bold text the key does nothing at a caret.
    assert_eq!(load("**b|old**").tool_state(Tool::Bold), ToolState { enabled: false, active: true });

    // Bold and then italic at the caret, before anything is typed.
    let mut editor = load("a |b");
    editor.run_tool(Tool::Bold).unwrap();
    assert_eq!(show(&editor), "a **|**b\n");
    assert!(editor.tool_state(Tool::Bold).active);
    assert!(!editor.tool_state(Tool::Italic).active);
    editor.run_tool(Tool::Italic).unwrap();
    assert_eq!(show(&editor), "a ***|***b\n");
    assert!(editor.tool_state(Tool::Bold).active && editor.tool_state(Tool::Italic).active);
    editor.run_tool(Tool::Bold).unwrap();
    assert_eq!(show(&editor), "a *|*b\n");
    assert!(!editor.tool_state(Tool::Bold).active && editor.tool_state(Tool::Italic).active);
    // Italic twice at either end of bold text comes back to where it was.
    for (start, pressed) in [("**bold**| and", "**bold***|* and\n"), ("a |**bold**", "a *|***bold**\n")] {
        let mut editor = load(start);
        editor.run_tool(Tool::Italic).unwrap();
        assert_eq!(show(&editor), pressed);
        assert!(editor.tool_state(Tool::Italic).active && !editor.tool_state(Tool::Bold).active);
        editor.run_tool(Tool::Italic).unwrap();
        assert_eq!(show(&editor).trim_end(), start);
    }

    // Nothing to undo yet, nothing that takes marks or a picture in code,
    // and no link without a selection or a link at the caret.
    assert_eq!(off("a|"), ["undo", "redo", "link"]);
    assert_eq!(
        off("```\n|\n```"),
        [
            "undo",
            "redo",
            "strong",
            "em",
            "strike",
            "code",
            "link",
            "image",
            "paragraph",
            "heading_1",
            "heading_2",
            "heading_3",
            "heading_4",
            "heading_5",
            "heading_6",
            "bullet_list",
            "numbered_list",
            "task_list"
        ]
    );
    // A table cell takes marks, but no other block.
    assert_eq!(
        off("| ‸a | b |\n| --- | --- |"),
        [
            "undo",
            "redo",
            "link",
            "paragraph",
            "heading_1",
            "heading_2",
            "heading_3",
            "heading_4",
            "heading_5",
            "heading_6",
            "bullet_list",
            "numbered_list",
            "task_list",
            "code_block",
            "math_block",
            "diagram",
            "table"
        ]
    );
    let mut editor = load("a|");
    editor.run_tool(Tool::Heading(1)).unwrap();
    assert!(editor.tool_state(Tool::Undo).enabled);
    assert!(!editor.tool_state(Tool::Redo).enabled);
    editor.run_tool(Tool::Undo).unwrap();
    assert!(editor.tool_state(Tool::Redo).enabled);
}

#[test]
fn a_tool_turns_the_block_and_back() {
    assert_eq!(press("so|me", Tool::Heading(2)), "## so|me");
    assert_eq!(press("## so|me", Tool::Heading(2)), "so|me");
    assert_eq!(press("## so|me", Tool::Heading(4)), "#### so|me");
    assert_eq!(press("a|", Tool::BulletList), "- a|");
    assert_eq!(press("- a|", Tool::BulletList), "a|");
    assert_eq!(press("- a|", Tool::NumberedList), "1. a|");
    assert_eq!(press("1. a|", Tool::TaskList), "- [ ] a|");
    assert_eq!(press("- [x] a|", Tool::TaskList), "a|");
    assert_eq!(press("# a|", Tool::Paragraph), "a|");
    assert!(!load("a|").run_tool(Tool::Paragraph).unwrap());
    // A mark at the caret puts its markers there.
    assert_eq!(press("a |b", Tool::Bold), "a **|**b");
}

#[test]
fn a_tool_puts_a_block_in_without_losing_text() {
    // An empty paragraph gives its place away.
    assert_eq!(press("a\n\n|", Tool::CodeBlock), "a\n\n```\n|\n```");
    assert_eq!(press("|", Tool::Diagram), "```mermaid\n|\n```");
    // A block with text stays and the new one follows.
    assert_eq!(press("so|me\n\nb", Tool::MathBlock), "some\n\n$$\n|\n$$\n\nb");
    assert_eq!(press("# a|", Tool::CodeBlock), "# a\n\n```\n|\n```");
    assert_eq!(press("a|", Tool::Table), "a\n\n| ‸ |  |\n| --- | --- |\n|  |  |");
    // In code a second block follows the first.
    assert_eq!(press("```\nx|\n```", Tool::CodeBlock), "```\nx\n```\n\n```\n|\n```");
}

#[test]
fn a_tool_acts_on_every_selected_block() {
    assert_eq!(press("«one\n\ntwo\n\nthree|", Tool::BulletList), "- «one\n- two\n- three|");
    assert_eq!(press("- «one\n- two\n- three|", Tool::BulletList), "«one\n\ntwo\n\nthree|");
    assert_eq!(press("«one\n\n- two\n\nthree|", Tool::NumberedList), "1. «one\n2. two\n3. three|");
    assert_eq!(on("- «one\n- two|"), ["bullet_list"]);
    assert_eq!(on("«one\n\n- two|"), Vec::<&str>::new());
}

#[test]
fn a_code_block_takes_the_selected_text() {
    assert_eq!(press("«one\n\ntwo\n\nthree|", Tool::CodeBlock), "```\n«one\ntwo\nthree|\n```");
    assert_eq!(press("a\n\nb« **c** d|\n\ne", Tool::CodeBlock), "a\n\n```\n«b **c** d|\n```\n\ne");
    assert_eq!(press("# «one\n\ntwo|", Tool::Diagram), "```mermaid\n«one\ntwo|\n```");
}

#[test]
fn a_list_kind_changes_the_whole_list() {
    assert_eq!(press("- one\n- t|wo\n- three", Tool::NumberedList), "1. one\n2. t|wo\n3. three");
    assert_eq!(press("- [ ] one\n- t|wo", Tool::NumberedList), "1. one\n2. t|wo");
    // Only the level of the list the item is on, and only its own list.
    assert_eq!(
        press("- one\n  - t|wo\n  - three\n- four", Tool::TaskList),
        "- one\n  - [ ] t|wo\n  - [ ] three\n- four"
    );
    assert_eq!(press("1. one\n\n- t|wo", Tool::TaskList), "1. one\n\n- [ ] t|wo");
    // Items that have the kind already keep their state.
    assert_eq!(press("- [x] one\n- t|wo", Tool::TaskList), "- [x] one\n- [ ] t|wo");
    assert_eq!(press("1. [x] one\n2. t|wo", Tool::TaskList), "- [x] one\n- [ ] t|wo");
    assert_eq!(press("3. «one\n\n- t|wo", Tool::NumberedList), "3. «one\n4. t|wo");
    // Out of the list goes only what is selected.
    assert_eq!(press("- one\n- t|wo\n- three", Tool::BulletList), "- one\n\nt|wo\n\n- three");
}
