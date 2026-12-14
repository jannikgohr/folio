//! The completion menu in an editor. The cases follow the wikilink and
//! mention tests of mindstream-notes.

use folio_editor::scenario::{load, show};
use folio_editor::{CompletionItem, CompletionMenu, CompletionSource, Editor, TriggerKind};

/// A host with three notes and two users.
struct Host;

impl CompletionSource for Host {
    fn items(&self, kind: TriggerKind, query: &str) -> Vec<CompletionItem> {
        let (names, link): (&[&str], fn(&str) -> String) = match kind {
            TriggerKind::Wikilink => (&["Garden", "Garlic", "Notes"], |name| format!("[[{name}]]")),
            TriggerKind::Mention => (&["alice", "bob"], |name| format!("@{name} ")),
            TriggerKind::Slash => (&["Garden note"], |name| format!("[[{name}]]")),
        };
        names
            .iter()
            .filter(|name| name.to_lowercase().starts_with(&query.to_lowercase()))
            .map(|name| CompletionItem::insert(*name, link(name)))
            .collect()
    }
}

fn typed(editor: &mut Editor, menu: &mut CompletionMenu, text: &str) {
    let mut buffer = [0; 4];
    for c in text.chars() {
        editor.insert(c.encode_utf8(&mut buffer)).unwrap();
        menu.update(editor, &Host);
    }
}

/// The buffer with `|` at the caret. A scenario cannot say this where the
/// caret is inside a wikilink, since `|` means something there.
fn buffer(editor: &Editor) -> String {
    let buffer = editor.buffer().unwrap();
    let mut text = buffer.text().to_owned();
    text.insert(buffer.selection().head, '|');
    text
}

/// An editor on one paragraph, with the caret at a buffer offset.
fn caret_at(text: &str, caret: usize) -> Editor {
    let mut editor = load(&format!("|{text}"));
    editor.set_selection(folio_editor::BufferSelection::caret(caret)).unwrap();
    editor
}

fn labels(menu: &CompletionMenu) -> Vec<&str> {
    menu.items().iter().map(|item| item.label.as_str()).collect()
}

#[test]
fn the_menu_follows_the_query() {
    let mut editor = load("see |");
    let mut menu = CompletionMenu::default();
    typed(&mut editor, &mut menu, "[");
    assert!(!menu.is_open(), "one bracket is no trigger");
    typed(&mut editor, &mut menu, "[");
    assert_eq!(labels(&menu), ["Garden", "Garlic", "Notes"]);
    typed(&mut editor, &mut menu, "gar");
    assert_eq!(labels(&menu), ["Garden", "Garlic"]);
    assert_eq!(menu.trigger().unwrap().query, "gar");

    // The highlight moves around the ends and goes back to the top when
    // the query changes.
    menu.step(true);
    assert_eq!(menu.highlight(), 1);
    menu.step(true);
    assert_eq!(menu.highlight(), 0);
    menu.step(false);
    assert_eq!(menu.highlight(), 1);
    menu.update(&editor, &Host);
    assert_eq!(menu.highlight(), 1, "an update that leaves the query alone keeps it");
    typed(&mut editor, &mut menu, "l");
    assert_eq!((labels(&menu), menu.highlight()), (vec!["Garlic"], 0));
}

#[test]
fn a_picked_item_replaces_the_trigger() {
    let mut editor = load("see | there");
    let mut menu = CompletionMenu::default();
    typed(&mut editor, &mut menu, "[[gar");
    // The pair of brackets that came with the typing goes as well.
    assert_eq!(buffer(&editor), "see [[gar|]] there");
    menu.step(true);
    assert!(menu.commit(&mut editor).unwrap());
    assert_eq!(buffer(&editor), "see [[Garlic]]| there");
    menu.update(&editor, &Host);
    assert!(!menu.is_open(), "the link that was written is no trigger");
    // One undo takes the picked item back.
    // The caret comes back as a place in the content, where a wikilink is
    // one unit, so it stands behind the link and not inside it.
    assert!(editor.undo());
    assert_eq!(buffer(&editor), "see [[gar]]| there");

    let mut editor = load("ping |");
    typed(&mut editor, &mut menu, "@b");
    assert_eq!(labels(&menu), ["bob"]);
    assert!(menu.commit(&mut editor).unwrap());
    assert_eq!(show(&editor), "ping @bob |\n");
    assert!(!menu.commit(&mut editor).unwrap(), "nothing is open");
}

#[test]
fn a_link_that_exists_can_be_pointed_elsewhere() {
    let mut editor = caret_at("[[Garden]] x", 5);
    let mut menu = CompletionMenu::default();
    menu.update(&editor, &Host);
    assert_eq!(labels(&menu), ["Garden", "Garlic"]);
    menu.step(true);
    menu.commit(&mut editor).unwrap();
    assert_eq!(buffer(&editor), "[[Garlic]]| x");
}

#[test]
fn escape_closes_the_menu_until_the_caret_leaves() {
    let mut editor = load("|");
    let mut menu = CompletionMenu::default();
    typed(&mut editor, &mut menu, "[[g");
    assert!(menu.is_open());
    menu.dismiss(&mut editor);
    typed(&mut editor, &mut menu, "a");
    assert!(!menu.is_open(), "typing on in the same trigger keeps it closed");
    // Out of the trigger and into a new one.
    editor.move_caret(true, false).unwrap();
    editor.move_caret(true, false).unwrap();
    menu.update(&editor, &Host);
    typed(&mut editor, &mut menu, " [[n");
    assert_eq!(labels(&menu), ["Notes"]);
}

#[test]
fn code_and_selections_have_no_menu() {
    for scenario in ["```\narr[[i|\n```", "use `arr[[i|` here", "```\n@ali|\n```", "`@ali|`", "«[[a|"] {
        assert_eq!(load(scenario).trigger(), None, "{scenario:?}");
    }
    assert!(load("mail@exam|").trigger().is_none());
    assert!(load("hi @ali|").trigger().is_some());
}

/// Type `/` and a query in a scenario, pick the first item and show the
/// document.
fn slash(scenario: &str, query: &str) -> String {
    let mut editor = load(scenario);
    let mut menu = CompletionMenu::default();
    typed(&mut editor, &mut menu, &format!("/{query}"));
    assert!(menu.is_open(), "/{query} in {scenario:?} opens the menu");
    assert!(menu.commit(&mut editor).unwrap());
    assert!(editor.doc().tree().is_valid(editor.doc().schema()));
    // One undo brings back what was typed, and one more the start.
    let done = show(&editor).trim_end().to_owned();
    assert!(editor.undo());
    assert!(show(&editor).contains(&format!("/{query}")), "undo after /{query} in {scenario:?}");
    assert!(editor.redo());
    assert_eq!(show(&editor).trim_end(), done);
    done
}

#[test]
fn a_slash_at_the_start_of_a_block_opens_the_menu() {
    let mut editor = load("|");
    let mut menu = CompletionMenu::default();
    typed(&mut editor, &mut menu, "/");
    assert_eq!(
        labels(&menu),
        [
            "Text",
            "Heading 1",
            "Heading 2",
            "Heading 3",
            "Heading 4",
            "Heading 5",
            "Heading 6",
            "Bullet list",
            "Numbered list",
            "Task list",
            "Quote",
            "Code block",
            "Math block",
            "Mermaid diagram",
            "Divider",
            "Table",
            // What the host adds comes last.
            "Garden note",
        ]
    );
    typed(&mut editor, &mut menu, "h");
    // `hr` is another name for the divider.
    assert_eq!(
        labels(&menu),
        ["Heading 1", "Heading 2", "Heading 3", "Heading 4", "Heading 5", "Heading 6", "Divider"]
    );
    typed(&mut editor, &mut menu, "2");
    assert_eq!(labels(&menu), ["Heading 2"]);
    // Nothing matches: the menu has no items and takes no keys.
    typed(&mut editor, &mut menu, "x");
    assert!(menu.items().is_empty());

    for (query, found) in [
        ("list", 3),
        ("todo", 1),
        ("hr", 1),
        ("code", 1),
        ("numbered", 1),
        ("g", 2),
        ("h5", 1),
        ("mermaid", 1),
        ("diagram", 1),
    ] {
        let mut editor = load("|");
        typed(&mut editor, &mut menu, &format!("/{query}"));
        assert_eq!(menu.items().len(), found, "/{query}");
    }

    // Only at the start of a block, not in code and not in a table.
    for scenario in ["a |", "km|", "```\n|\n```", "| ‸ | b |\n| --- | --- |"] {
        let mut editor = load(scenario);
        typed(&mut editor, &mut menu, "/h");
        assert!(!menu.is_open(), "{scenario:?}");
    }
    let mut editor = load("|");
    typed(&mut editor, &mut menu, "/a b");
    assert!(!menu.is_open(), "a blank ends the query");
}

#[test]
fn a_command_changes_the_block() {
    assert_eq!(slash("|", "h2"), "## |");
    assert_eq!(slash("|some text", "h1"), "# |some text");
    assert_eq!(slash("|a", "h4"), "#### |a");
    assert_eq!(slash("|a", "h5"), "##### |a");
    assert_eq!(slash("|a", "h6"), "###### |a");
    assert_eq!(slash("|a", "bullet"), "- |a");
    assert_eq!(slash("|a", "numbered"), "1. |a");
    assert_eq!(slash("|a", "todo"), "- [ ] |a");
    assert_eq!(slash("|a", "quote"), "> |a");
    assert_eq!(slash("|a", "code"), "```\n|a\n```");
    assert_eq!(slash("# |a", "text"), "|a");
    // A list item becomes a heading and its children move out.
    assert_eq!(slash("- |a\n  - b", "h3"), "### |a\n\n- b");
    assert_eq!(slash("- |a", "todo"), "- [ ] |a");
    assert_eq!(slash("> |a", "bullet"), "> - |a");
}

#[test]
fn a_command_puts_a_block_in() {
    // An empty paragraph gives its place away.
    assert_eq!(slash("a\n\n|", "divider"), "a\n\n---\n\n|");
    assert_eq!(slash("|", "table"), "| ‸ |  |\n| --- | --- |\n|  |  |");
    assert_eq!(slash("a\n\n|\n\nb", "table"), "a\n\n| ‸ |  |\n| --- | --- |\n|  |  |\n\nb");
    // A block with text keeps its place and the new block follows.
    assert_eq!(slash("|a", "divider"), "a\n\n---\n\n|");
    assert_eq!(slash("|a\n\nb", "divider"), "a\n\n---\n\n|b");
    assert_eq!(slash("|a", "table"), "a\n\n| ‸ |  |\n| --- | --- |\n|  |  |");
    // A diagram is a new Mermaid code block, as the `diagram` tool puts in.
    assert_eq!(slash("|", "mermaid"), "```mermaid\n|\n```");
    assert_eq!(slash("|a", "diagram"), "a\n\n```mermaid\n|\n```");
    assert_eq!(slash("- |a\n- b", "divider"), "- a\n\n---\n\n- |b");
    // The host's own item is Markdown, as for the other triggers.
    assert_eq!(slash("|", "garden"), "[[Garden note]]|");
}
