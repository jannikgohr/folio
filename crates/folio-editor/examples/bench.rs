//! Timings for a large note: `cargo run --release -p folio-editor --example bench`.
//!
//! Prints how long it takes to open a note of about one megabyte and to
//! handle a key in it. With `--check` it fails when a number is over its
//! limit, which is what CI runs.

use std::sync::Arc;
use std::time::{Duration, Instant};

use folio_editor::{Editor, Selection};
use folio_markdown::{export, import};
use folio_model::{Affinity, Doc, Origin, Parent, Position, Schema, TextKind};

/// A note of about `bytes` bytes with the mix of blocks a real note has.
fn note(bytes: usize) -> String {
    let blocks = [
        "## Section {n}\n\n",
        "A paragraph with **bold**, *emphasis*, `code` and a [link](https://example.com/{n}) in it, long enough to wrap once.\n\n",
        "- An item about [[Note {n}]]\n  - A nested item with ~~struck~~ text\n- [ ] An open task\n\n",
        "> A quote that says something about {n}.\n\n",
        "```rust\nfn f{n}() -> usize {\n    {n}\n}\n```\n\n",
        "Plain text without any syntax at all, which is what most of a note is made of in the end.\n\n",
    ];
    let mut out = String::with_capacity(bytes + 256);
    let mut n = 0;
    while out.len() < bytes {
        out.push_str(&blocks[n % blocks.len()].replace("{n}", &n.to_string()));
        n += 1;
    }
    out
}

fn time<R>(f: impl FnOnce() -> R) -> (R, Duration) {
    let start = Instant::now();
    let result = f();
    (result, start.elapsed())
}

/// The median of several runs of something that changes the editor.
fn median(runs: usize, mut f: impl FnMut()) -> Duration {
    let mut times: Vec<Duration> = (0..runs).map(|_| time(&mut f).1).collect();
    times.sort();
    times[runs / 2]
}

fn main() {
    let check = std::env::args().any(|arg| arg == "--check");
    let markdown = note(1_000_000);

    let (blocks, import_time) = time(|| import(&markdown));
    let (doc, build_time) = time(|| {
        let mut doc = Doc::new(Arc::new(Schema::core()));
        doc.edit(Origin::System, |edit| edit.insert_trees(Parent::Root, 0, &blocks)).unwrap();
        doc
    });
    let (tree, tree_time) = time(|| doc.tree());
    let count = tree.iter().count();
    let middle = tree
        .iter()
        .filter(|node| doc.schema().spec(&node.kind).text == TextKind::Rich)
        .nth(count / 3)
        .map(|node| Position::new(node.id.clone(), 0, Affinity::After))
        .unwrap();
    let (_, export_time) = time(|| export(&tree.to_blocks()));

    let mut editor = Editor::new(doc);
    editor.select(&Selection::caret(middle)).unwrap();
    let key = median(200, || editor.insert("a").unwrap());
    let enter = median(50, || {
        editor.enter().unwrap();
        editor.backspace().unwrap();
    }) / 2;
    let moved = median(200, || editor.move_caret(true, false).unwrap());
    let read = median(20, || drop(editor.doc().tree()));

    // The file changed on disk: one line somewhere in the middle, and
    // then the file as it was.
    let changed = markdown
        .replacen("Section 400", "Section four hundred", 1)
        .replacen("Section 100\n", "Section 100\n\nA new paragraph.\n", 1)
        .replacen("## Section 700\n\n", "", 1);
    let blocks = import(&changed);
    let (_, sync_edit) = time(|| assert!(editor.sync_blocks(&blocks).unwrap()));
    let (_, sync_same) = time(|| assert!(!editor.sync_blocks(&blocks).unwrap()));
    // And every block of it at once.
    let other = import(&markdown.replace(' ', "  x "));
    let (_, sync_all) = time(|| assert!(editor.sync_blocks(&other).unwrap()));

    let open = import_time + build_time + tree_time;
    println!("note: {} bytes, {count} blocks", markdown.len());
    println!("open: {open:?} (import {import_time:?}, build {build_time:?}, tree {tree_time:?})");
    println!("export: {export_time:?}");
    println!("type a character: {key:?}");
    println!("enter: {enter:?}");
    println!("move the caret: {moved:?}");
    println!("read the tree: {read:?}");
    println!("take in a file: three places changed {sync_edit:?}, none {sync_same:?}, all {sync_all:?}");

    // Generous limits: a shared CI machine is slower than a laptop, and the
    // point is to catch a change that makes something ten times slower.
    let limits = [
        ("open", open, 3000),
        ("type a character", key, 8),
        ("enter", enter, 30),
        ("take in a changed file", sync_edit, 1500),
    ];
    let mut failed = false;
    for (name, took, limit) in limits {
        if took > Duration::from_millis(limit) {
            println!("TOO SLOW: {name} took {took:?}, the limit is {limit} ms");
            failed = true;
        }
    }
    if check && failed {
        std::process::exit(1);
    }
}
