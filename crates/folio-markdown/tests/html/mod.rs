//! Renders imported blocks to HTML the way the spec examples state it,
//! and holds the importer to a list of the examples that differ.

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
                    match item.attrs.get(attr::CHECKED) {
                        Some(AttrValue::Bool(true)) => {
                            out.push_str("<input checked=\"\" disabled=\"\" type=\"checkbox\"> ")
                        }
                        Some(_) => out.push_str("<input disabled=\"\" type=\"checkbox\"> "),
                        None => {}
                    }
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
            kind::TABLE => table(block, out),
            _ => {
                out.push_str(&block.text.plain_text());
                out.push('\n');
            }
        }
    }
}

fn table(block: &Block, out: &mut String) {
    let align = match block.attrs.get(attr::ALIGN) {
        Some(AttrValue::Str(align)) => align.chars().collect(),
        _ => Vec::new(),
    };
    let row = |row: &Block, tag: &str, out: &mut String| {
        out.push_str("<tr>\n");
        for (column, cell) in row.children.iter().enumerate() {
            write!(out, "<{tag}").unwrap();
            match align.get(column) {
                Some('l') => out.push_str(" align=\"left\""),
                Some('c') => out.push_str(" align=\"center\""),
                Some('r') => out.push_str(" align=\"right\""),
                _ => {}
            }
            out.push('>');
            inline(&cell.text, out);
            writeln!(out, "</{tag}>").unwrap();
        }
        out.push_str("</tr>\n");
    };
    out.push_str("<table>\n<thead>\n");
    let (head, body) = block.children.split_first().expect("a table has a header row");
    row(head, "th", out);
    out.push_str("</thead>\n");
    if !body.is_empty() {
        out.push_str("<tbody>\n");
        for line in body {
            row(line, "td", out);
        }
        out.push_str("</tbody>\n");
    }
    out.push_str("</table>\n");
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

/// Import each example in `spec`, a JSON file in `tests/data`, and compare
/// its HTML with the spec's. Examples of the `skipped` sections are left
/// out. The examples that differ must be the ones listed in `known`.
pub fn check(spec: &str, known: &str, skipped: &[&str]) {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    let spec = std::fs::read_to_string(data.join(spec)).unwrap();
    let examples: serde_json::Value = serde_json::from_str(&spec).unwrap();

    let mut failed: BTreeMap<u64, String> = BTreeMap::new();
    let mut total = 0;
    for example in examples.as_array().unwrap() {
        let section = example["section"].as_str().unwrap();
        if skipped.contains(&section) {
            continue;
        }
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
            failed.insert(example["example"].as_u64().unwrap(), section.to_owned());
        }
    }

    let list = data.join(known);
    let actual: String = failed.iter().map(|(number, section)| format!("{number} {section}\n")).collect();
    if std::env::var_os("FOLIO_BLESS").is_some() {
        std::fs::write(&list, &actual).unwrap();
    }
    let known = std::fs::read_to_string(&list).unwrap_or_default();
    println!("{} of {total} examples import as the spec says", total - failed.len());
    assert_eq!(actual, known, "the examples that differ from the spec changed");
}
