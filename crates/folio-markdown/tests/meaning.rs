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
    // "[<https://a.b>](/u)" saves as "\\[<https://a.b>](/u)": Folio forms
    // no link around an autolink, CommonMark does.
    if raw_html(markdown).split("</a>").any(|piece| piece.matches("<a ").count() > 1) {
        return true;
    }
    // "*a<b>c*</b>" reads as "*a" and strong "c*": Folio does not pair
    // emphasis across a tag, CommonMark does.
    let tag_and_delimiter = |text: &str| {
        ["<b>", "<strong>", "<em>", "<del>", "<code>"].iter().any(|tag| text.contains(tag))
            && text.contains(['*', '_'])
    };
    tag_and_delimiter(markdown) || tag_and_delimiter(saved)
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: std::env::var_os("PROPTEST_CASES").map_or(1000, |_| ProptestConfig::default().cases),
        ..ProptestConfig::default()
    })]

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

#[test]
fn a_link_around_an_autolink_is_a_known_loss() {
    let markdown = "- [<https://a.b>\\[t](/u)";
    let saved = export(&import(markdown));
    assert_ne!(html(markdown), html(&saved));
    assert!(known_loss(markdown, &saved), "{saved:?}");
    assert!(!known_loss("[a](/u)<https://a.b>", "[a](/u)<https://a.b>\n"));
}
