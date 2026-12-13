//! A document, then keys after a NUL byte. The view types, selects and
//! presses keys in UTF-16, as the web view does. Nothing panics, and after
//! every answer the view holds the projection's text.

#![no_main]

use arbitrary::Unstructured;
use folio_fuzz::{Op, Pane, open};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let (markdown, ops) = data.split_at(data.iter().position(|&byte| byte == 0).unwrap_or(data.len()));
    if markdown.len() > 4096 {
        return;
    }
    let mut pane = Pane::new(open(&String::from_utf8_lossy(markdown), 1));
    let mut u = Unstructured::new(ops.get(1..).unwrap_or_default());
    for _ in 0..64 {
        let Ok(op) = u.arbitrary::<Op>() else { break };
        if std::env::var_os("FUZZ_DEBUG").is_some() {
            eprintln!("{op:?}");
        }
        pane.run(op);
    }
});
