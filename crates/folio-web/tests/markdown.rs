//! The web view saves what `folio-markdown` would save.

#[path = "../../folio-markdown/tests/common/mod.rs"]
mod common;

use common::arb_markdown;
use folio_markdown::{export, import};
use folio_web::Session;
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn a_session_saves_what_export_writes(markdown in arb_markdown()) {
        let blocks = import(&markdown);
        // An empty file opens as one empty paragraph.
        let expected = if blocks.is_empty() { "<br>\n".to_owned() } else { export(&blocks) };
        prop_assert_eq!(Session::open(&markdown).markdown(), expected);
    }
}
