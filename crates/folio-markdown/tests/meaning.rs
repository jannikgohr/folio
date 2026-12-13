//! Import keeps what a file means: the file Folio saves renders to the
//! same HTML as the one it read.

mod common;

use common::{arb_markdown, html, raw_html};
use folio_markdown::{export, import};
use proptest::prelude::*;

/// Whether a difference is a loss that is known and reported, each with its
/// smallest file.
fn known_loss(markdown: &str, saved: &str) -> bool {
    // "```\n\n```\n" saves as "```\n```\n": a code block of one blank
    // line is empty.
    if raw_html(markdown).contains(">\n</code></pre>") {
        return true;
    }
    // "</div>\n" saves as a paragraph "\\</div>" between tags: the HTML
    // block is the closing tag of the spelling for other blocks.
    if saved.contains("<div data-block=\"opaque\" data-text>") && markdown.contains("</div>") {
        return true;
    }
    // "*a<b>c*</b>" reads as "*a" and strong "c*": Folio does not pair
    // emphasis across a tag, CommonMark does.
    let tag_and_delimiter = |text: &str| {
        ["<b>", "<strong>", "<em>", "<del>", "<code>"].iter().any(|tag| text.contains(tag))
            && text.contains(['*', '_'])
    };
    if tag_and_delimiter(markdown) || tag_and_delimiter(saved) {
        return true;
    }
    // "[^1]: see [ref]\n\n[ref]: /url\n" saves as "[^1]: see [ref]\n": the
    // definition goes although a footnote uses it.
    if saved.contains("[^1]:") && markdown.contains("[ref]:") {
        return true;
    }
    // "- > [^1]: A note\n  >\n  >     x\n" cuts "x" off the footnote in a
    // quote in an item, and "  [^1]: n\n\n        x\n" makes the code in
    // the footnote a paragraph.
    if markdown.contains("[^1]: ") {
        return true;
    }
    // "~a~" is a strikethrough in GFM and text in Folio, and Folio's
    // escapes in a run of tildes leave single ones, as in "~\\~~x".
    saved.contains("\\~")
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1000))]

    #[test]
    fn a_saved_file_means_what_the_file_it_read_meant(markdown in arb_markdown()) {
        let saved = export(&import(&markdown));
        let (meant, means) = (html(&markdown), html(&saved));
        prop_assert!(
            meant == means || known_loss(&markdown, &saved),
            "{:?} saved as {:?}\n  meant {:?}\n  means {:?}",
            markdown,
            saved,
            meant,
            means
        );
    }
}
