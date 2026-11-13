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

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;

use folio_markdown::{attr, import};
use folio_model::{AttrValue, Block, Inline, MarkValue, Marks, Span, kind, mark};

fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}

/// Percent-encode a URL the way the reference implementation does.
fn url(href: &str, out: &mut String) {
    let mut encoded = String::new();
    for byte in href.bytes() {
        if byte.is_ascii_alphanumeric() || b";/?:@&=+$,-_.!~*'()#%".contains(&byte) {
            encoded.push(byte as char);
        } else {
            write!(encoded, "%{byte:02X}").unwrap();
        }
    }
    escape(&encoded, out);
}

const ORDER: [&str; 5] = [mark::LINK, mark::EM, mark::STRONG, mark::STRIKE, mark::CODE];

fn open(name: &str, value: &MarkValue, out: &mut String) {
    match (name, value) {
        (mark::EM, _) => out.push_str("<em>"),
        (mark::STRONG, _) => out.push_str("<strong>"),
        (mark::STRIKE, _) => out.push_str("<del>"),
        (mark::CODE, _) => out.push_str("<code>"),
        (mark::LINK, MarkValue::Attrs(attrs)) => {
            out.push_str("<a href=\"");
            url(attrs.get("href").map_or("", String::as_str), out);
            out.push('"');
            if let Some(title) = attrs.get("title") {
                out.push_str(" title=\"");
                escape(title, out);
                out.push('"');
            }
            out.push('>');
        }
        _ => {}
    }
}

fn close(name: &str, out: &mut String) {
    out.push_str(match name {
        mark::EM => "</em>",
        mark::STRONG => "</strong>",
        mark::STRIKE => "</del>",
        mark::CODE => "</code>",
        mark::LINK => "</a>",
        _ => "",
    });
}

fn inline(content: &Inline, out: &mut String) {
    let spans = content.spans();
    let mut stack: Vec<(&String, &MarkValue)> = Vec::new();
    for (index, span) in spans.iter().enumerate() {
        let marks: &Marks = span.marks();
        let keep =
            stack.iter().position(|(name, value)| marks.get(*name) != Some(value)).unwrap_or(stack.len());
        while stack.len() > keep {
            close(stack.pop().unwrap().0, out);
        }
        let mut opening: Vec<(&String, &MarkValue, usize)> = marks
            .iter()
            .filter(|(name, _)| !stack.iter().any(|(open, _)| open == name))
            .map(|(name, value)| {
                let reach =
                    spans[index..].iter().take_while(|span| span.marks().get(name) == Some(value)).count();
                (name, value, reach)
            })
            .collect();
        let rank = |name: &str| ORDER.iter().position(|other| *other == name).unwrap_or(ORDER.len());
        opening.sort_by_key(|(name, _, reach)| (std::cmp::Reverse(*reach), rank(name)));
        for (name, value, _) in opening {
            open(name, value, out);
            stack.push((name, value));
        }
        match span {
            Span::Text { text, .. } => escape(text, out),
            Span::Atom { atom, .. } => {
                let get = |key: &str| atom.attrs.get(key).map_or("", String::as_str);
                match atom.kind.as_str() {
                    "html" => out.push_str(get("source")),
                    "image" => {
                        out.push_str("<img src=\"");
                        url(get("src"), out);
                        out.push_str("\" alt=\"");
                        escape(get("alt"), out);
                        out.push('"');
                        if atom.attrs.contains_key("title") {
                            out.push_str(" title=\"");
                            escape(get("title"), out);
                            out.push('"');
                        }
                        out.push_str(" />");
                    }
                    _ => {}
                }
            }
        }
    }
    while let Some((name, _)) = stack.pop() {
        close(name, out);
    }
}

fn ordered(block: &Block) -> bool {
    block.attrs.get(attr::ORDERED) == Some(&AttrValue::Bool(true))
}

fn blocks(siblings: &[Block], out: &mut String) {
    let mut index = 0;
    while index < siblings.len() {
        let block = &siblings[index];
        index += 1;
        match block.kind.as_str() {
            kind::PARAGRAPH if block.text.is_empty() => out.push_str("<br>\n"),
            kind::PARAGRAPH => {
                out.push_str("<p>");
                inline(&block.text, out);
                out.push_str("</p>\n");
            }
            kind::HEADING => {
                let Some(AttrValue::Int(level)) = block.attrs.get(attr::LEVEL) else { panic!("no level") };
                write!(out, "<h{level}>").unwrap();
                inline(&block.text, out);
                writeln!(out, "</h{level}>").unwrap();
            }
            kind::QUOTE => {
                out.push_str("<blockquote>\n");
                blocks(&block.children, out);
                out.push_str("</blockquote>\n");
            }
            kind::CODE_BLOCK => {
                out.push_str("<pre><code");
                if let Some(AttrValue::Str(info)) = block.attrs.get(attr::INFO) {
                    out.push_str(" class=\"language-");
                    escape(info.split_whitespace().next().unwrap_or(""), out);
                    out.push('"');
                }
                out.push('>');
                let code = block.text.plain_text();
                escape(&code, out);
                if !code.is_empty() {
                    out.push('\n');
                }
                out.push_str("</code></pre>\n");
            }
            kind::DIVIDER => out.push_str("<hr />\n"),
            kind::LIST_ITEM => {
                // Items of one kind in a row are a list. A start number
                // begins a new one.
                let mut end = index;
                while end < siblings.len()
                    && siblings[end].kind == kind::LIST_ITEM
                    && ordered(&siblings[end]) == ordered(block)
                    && !siblings[end].attrs.contains_key(attr::START)
                {
                    end += 1;
                }
                let tag = if ordered(block) { "ol" } else { "ul" };
                match block.attrs.get(attr::START) {
                    Some(AttrValue::Int(start)) if *start != 1 => {
                        writeln!(out, "<{tag} start=\"{start}\">").unwrap()
                    }
                    _ => writeln!(out, "<{tag}>").unwrap(),
                }
                for item in &siblings[index - 1..end] {
                    out.push_str("<li>");
                    if !item.text.is_empty() {
                        out.push_str("<p>");
                        inline(&item.text, out);
                        out.push_str("</p>\n");
                    }
                    blocks(&item.children, out);
                    out.push_str("</li>\n");
                }
                writeln!(out, "</{tag}>").unwrap();
                index = end;
            }
            _ => {
                out.push_str(&block.text.plain_text());
                out.push('\n');
            }
        }
    }
}

/// Remove what Folio does not keep: the paragraph tags inside list items,
/// which tell tight lists from loose ones, and line breaks next to tags.
fn normalize(html: &str) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let tag = ["<li>", "</li>", "<p>", "</p>"].into_iter().find(|tag| rest.starts_with(tag));
        match tag {
            Some("<li>") => depth += 1,
            Some("</li>") => depth = depth.saturating_sub(1),
            _ => {}
        }
        match tag {
            Some("<p>") if depth > 0 => {}
            Some("</p>") if depth > 0 => out.push('¶'),
            Some(tag) => out.push_str(tag),
            None => out.push('<'),
        }
        rest = &rest[tag.map_or(1, str::len)..];
    }
    out.push_str(rest);
    loop {
        let next = out.replace(">\n", ">").replace("\n<", "<").replace("\n¶", "¶").replace("¶\n", "¶");
        if next == out {
            break;
        }
        out = next;
    }
    out.replace("¶<", "<").trim().to_owned()
}

#[test]
fn spec_examples_import_as_the_spec_says() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    let spec = std::fs::read_to_string(data.join("commonmark-0.31.2.json")).unwrap();
    let examples: serde_json::Value = serde_json::from_str(&spec).unwrap();

    let mut failed: BTreeMap<u64, String> = BTreeMap::new();
    let mut total = 0;
    for example in examples.as_array().unwrap() {
        total += 1;
        let markdown = example["markdown"].as_str().unwrap();
        let mut html = String::new();
        blocks(&import(markdown), &mut html);
        if normalize(&html) != normalize(example["html"].as_str().unwrap()) {
            if std::env::var_os("FOLIO_SHOW").is_some() {
                println!(
                    "#{} {:?}\n  got  {:?}\n  want {:?}",
                    example["example"],
                    markdown,
                    normalize(&html),
                    normalize(example["html"].as_str().unwrap())
                );
            }
            failed.insert(
                example["example"].as_u64().unwrap(),
                example["section"].as_str().unwrap().to_owned(),
            );
        }
    }

    let list = data.join("commonmark-known-failures.txt");
    let actual: String = failed.iter().map(|(number, section)| format!("{number} {section}\n")).collect();
    if std::env::var_os("FOLIO_BLESS").is_some() {
        std::fs::write(&list, &actual).unwrap();
    }
    let known = std::fs::read_to_string(&list).unwrap_or_default();
    println!("{} of {total} examples import as the spec says", total - failed.len());
    assert_eq!(actual, known, "the examples that differ from the spec changed");
}
