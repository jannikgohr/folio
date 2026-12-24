//! Import keeps what a file means: the file Folio saves renders to the
//! same HTML as the one it read.

mod common;

use common::{arb_markdown, html, known_loss};
use folio_markdown::{export, import};

#[test]
fn an_html_block_in_a_tight_item_loses_the_blanks_in_front_of_it() {
    let markdown = "- a\n     </div>\n  b\n";
    let saved = export(&import(markdown));
    assert_ne!(html(markdown), html(&saved));
    assert!(known_loss(markdown, &saved));
}

#[test]
fn an_html_block_at_the_items_indent_keeps_its_meaning() {
    let markdown = "- a\n  </div>\n  b\n";
    let saved = export(&import(markdown));
    assert_eq!(html(markdown), html(&saved));
    assert!(!known_loss(markdown, &saved));
}
#[test]
fn an_empty_task_item_before_a_code_block_keeps_its_meaning() {
    for box_ in ["[x]", "[ ]"] {
        for markdown in [
            format!("- {box_}\n\n```js\nlet a = 1;\n```\n"),
            format!("- {box_}\n\n  ```js\n  let a = 1;\n  ```\n"),
            format!("- {box_}\n  ```js\n  let a = 1;\n  ```\n"),
        ] {
            let saved = export(&import(&markdown));
            assert_eq!(html(&markdown), html(&saved), "{markdown:?} saved as {saved:?}");
            assert!(!html(&saved).contains(box_), "{saved:?}");
        }
    }
}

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
