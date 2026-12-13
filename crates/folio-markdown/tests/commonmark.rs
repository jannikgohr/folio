//! The CommonMark spec examples, run through import.
//!
//! The spec states its expectations as HTML, so the test renders the
//! imported blocks to HTML and compares. Folio leaves some things out on
//! purpose, such as hard line breaks and the difference between tight and
//! loose lists. The examples that differ are listed in
//! `data/commonmark-known-failures.txt`, and the test fails when that list
//! and reality drift apart in either direction. Run with `FOLIO_BLESS=1`
//! to rewrite the list after a deliberate change, and with `FOLIO_SHOW=1`
//! and `--nocapture` to see each difference.
//!
//! Why the listed examples differ:
//!
//! - Marks are a set, so emphasis inside emphasis is one emphasis.
//! - A line break in text is a character. Hard breaks keep their backslash
//!   or spaces, blanks before a line break stay, and a code span keeps its
//!   line breaks.
//! - `[[x]]` is a wikilink, `\|` keeps its backslash for tables, and a link
//!   needs text.
//! - A file that starts with `---`, lines and `---` has frontmatter.
//! - Bullet lists with different markers are one list.
//! - The info string of a code block is kept as written.
//! - `&#0;` is U+0000 and names for two characters are not references.
//! - An HTML block loses the blanks in front of its first line.
//!
//! The examples are from the CommonMark spec 0.31.2 by John MacFarlane,
//! licensed CC BY-SA 4.0, https://spec.commonmark.org/0.31.2/.

mod html;

#[test]
fn spec_examples_import_as_the_spec_says() {
    html::check("commonmark-0.31.2.json", "commonmark-known-failures.txt", &[]);
}
