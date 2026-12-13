//! Any file imports, saves, and reads back as what it imported.

#![no_main]

use folio_markdown::{canonical, export, export_checked, import};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(markdown) = std::str::from_utf8(data) else { return };
    let blocks = import(markdown);
    let saved = export(&blocks);
    assert_eq!(canonical(&import(&saved)), canonical(&blocks), "{markdown:?} saved as {saved:?}");
    assert_eq!(export(&import(&saved)), saved, "a second save of {markdown:?} changes the file");
    if let Err(error) = export_checked(&blocks) {
        panic!("{markdown:?} is not saved: {error}");
    }
});
