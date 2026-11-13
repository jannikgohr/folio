//! Print a Markdown file the way Folio would save it.

use folio_markdown::{export, import};

fn main() {
    let path = std::env::args().nth(1).expect("usage: normalize <file.md>");
    let markdown = std::fs::read_to_string(&path).expect("the file is readable UTF-8");
    print!("{}", export(&import(&markdown)));
}
