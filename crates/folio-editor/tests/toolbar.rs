//! The selection toolbar and the link popover.

use folio_editor::scenario::{load, show};
use folio_editor::{LinkPopover, ToolbarItem};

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
