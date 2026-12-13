//! Import keeps what a file means: the file Folio saves renders to the
//! same HTML as the one it read.

mod common;

use common::{arb_markdown, html, known_loss};
use folio_markdown::{export, import};
use proptest::prelude::*;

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
