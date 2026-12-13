//! Real files: whatever import makes of a file must survive a save.
//!
//! The test always runs over this repository's own documents and the
//! notes in `tests/corpus`, and checks that a saved file means what the
//! file it read meant, as `tests/meaning.rs` does. Set
//! `FOLIO_CORPUS` to more files or directories, separated by `:`, to run
//! it over notes that are not checked in.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{html, known_loss};
use folio_markdown::{export, export_checked, import};

fn collect(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_dir() {
        let mut entries: Vec<PathBuf> =
            fs::read_dir(path).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
        entries.sort();
        entries.iter().for_each(|entry| collect(entry, out));
    } else if path.extension().is_some_and(|extension| extension == "md") {
        out.push(path.to_owned());
    }
}

#[test]
fn a_saved_file_reads_back_the_same() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    collect(&root.join("README.md"), &mut files);
    collect(&root.join("docs"), &mut files);
    collect(&root.join("crates/folio-markdown/tests/data"), &mut files);
    collect(&root.join("crates/folio-markdown/tests/corpus"), &mut files);
    if let Ok(extra) = std::env::var("FOLIO_CORPUS") {
        extra.split(':').for_each(|path| collect(Path::new(path), &mut files));
    }
    assert!(files.len() >= 3, "the repository's documents are part of the corpus");

    let mut failures = Vec::new();
    for file in &files {
        // Files that are not UTF-8 are not Markdown Folio opens.
        let Ok(markdown) = fs::read_to_string(file) else { continue };
        let blocks = import(&markdown);
        match export_checked(&blocks) {
            Err(error) => failures.push(format!("{}: {error}", file.display())),
            Ok(saved) if export(&import(&saved)) != saved => {
                failures.push(format!("{}: a second save changes the file", file.display()));
            }
            Ok(saved) if html(&markdown) != html(&saved) && !known_loss(&markdown, &saved) => {
                failures.push(format!("{}: the saved file means something else", file.display()));
            }
            Ok(_) => {}
        }
    }
    assert!(failures.is_empty(), "{} of {} files:\n{}", failures.len(), files.len(), failures.join("\n"));
    println!("{} files", files.len());
}
