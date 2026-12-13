//! Whatever a block's text holds, writing it and reading it back gives
//! the same content, with and without the standard extensions.

#![no_main]

use folio_markdown::Syntax;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&which, rest)) = data.split_first() else { return };
    let Ok(src) = std::str::from_utf8(rest) else { return };
    let syntax = if which & 1 == 0 { Syntax::standard() } else { Syntax::core() };
    let content = syntax.parse_inline(src).content;
    assert!(content.is_valid(), "{src:?} parses to invalid content");
    let out = syntax.serialize_inline(&content);
    assert_eq!(syntax.parse_inline(&out).content, content, "{src:?} via {out:?}");
});
