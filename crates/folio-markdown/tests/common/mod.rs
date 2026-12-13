//! What a Markdown file means, as HTML, and text to test that with.
//!
//! [`html`] renders a file with pulldown-cmark and the extensions Folio
//! reads, then removes what Folio leaves out on purpose, see the top of
//! `tests/commonmark.rs`. Two files that render the same say the same.

#![allow(dead_code)]

use std::collections::BTreeMap;

use proptest::prelude::*;
use pulldown_cmark::{Options, Parser, html::push_html};

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_WIKILINKS
}

/// The meaning of a Markdown file as HTML.
pub fn html(markdown: &str) -> String {
    normalize(&raw_html(markdown))
}

/// Whether a difference is a loss that is known and reported, each with its
/// smallest file.
pub fn known_loss(markdown: &str, saved: &str) -> bool {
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
    // "- a\n     </div>\n  b" saves the HTML block as "  </div>": it loses
    // the blanks in front of it, which show between the item's lines.
    if html_block_lost_blanks(markdown, saved) {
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

/// Whether a line of `markdown` that starts with a tag is a line of
/// `saved` with fewer blanks in front, inside a container that indents it.
fn html_block_lost_blanks(markdown: &str, saved: &str) -> bool {
    let blanks = |line: &str| line.len() - line.trim_start_matches(' ').len();
    markdown.lines().filter(|line| line.trim_start().starts_with('<')).any(|line| {
        saved
            .lines()
            .any(|kept| kept.trim_start() == line.trim_start() && (1..blanks(line)).contains(&blanks(kept)))
    })
}

/// The HTML pulldown-cmark renders, before normalizing.
pub fn raw_html(markdown: &str) -> String {
    // pulldown-cmark leaves the line break out of indented code at the end
    // of a file without one.
    let markdown = if markdown.ends_with('\n') { markdown.to_owned() } else { format!("{markdown}\n") };
    let mut out = String::new();
    push_html(&mut out, Parser::new_ext(&markdown, options()));
    out
}

/// Remove what Folio does not keep, as listed at the top of
/// `tests/commonmark.rs`, and what HTML does not show.
fn normalize(html: &str) -> String {
    marks(&lists(&blanks(&tags(&breaks(&paragraphs(html))))))
}

/// Tags that start or end a block, and comments, which may be blocks.
/// Blanks next to them do not show.
const BLOCK_TAGS: [&str; 18] = [
    "<p>",
    "</p>",
    "<h",
    "</h",
    "<ul",
    "</ul>",
    "<ol",
    "</ol>",
    "<li>",
    "</li>",
    "<blockquote",
    "</blockquote>",
    "<pre>",
    "</pre>",
    "<hr",
    "<table",
    "<div",
    "<!--",
];

fn at_block_tag(html: &str) -> bool {
    html.is_empty() || BLOCK_TAGS.iter().any(|tag| html.starts_with(tag))
}

/// The text outside code, changed by `f`, which also gets what follows.
fn outside_code(html: &str, f: impl Fn(&str, &str) -> String) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(at) = ["<pre><code", "<code>"].iter().filter_map(|tag| rest.find(tag)).min() {
        out.push_str(&f(&rest[..at], &rest[at..]));
        let close = if rest[at..].starts_with("<pre>") { "</pre>" } else { "</code>" };
        let end = rest[at..].find(close).map_or(rest.len(), |end| at + end + close.len());
        out.push_str(&rest[at..end]);
        rest = &rest[end..];
    }
    out.push_str(&f(rest, ""));
    out
}

/// A line break in text is a character, and a hard break keeps its
/// backslash or blanks, so a backslash in text and a hard break can no
/// longer be told apart. Backslashes and blanks in front of a line break
/// inside a block do not count, and neither does a hard break.
fn breaks(html: &str) -> String {
    outside_code(html, |text, after| {
        let text = text.replace("<br />", "");
        let mut out = String::new();
        let lines: Vec<&str> = text.split('\n').collect();
        for (index, line) in lines.iter().enumerate() {
            let next = match lines.get(index + 1) {
                None => {
                    out.push_str(line);
                    break;
                }
                Some(&"") if index + 2 == lines.len() => after,
                Some(next) => next,
            };
            if BLOCK_TAGS.iter().any(|tag| next.starts_with(tag)) {
                out.push_str(line);
            } else {
                out.push_str(line.trim_end_matches([' ', '\\']));
            }
            out.push('\n');
        }
        out
    })
}

/// Folio writes a mark or atom that its own syntax cannot hold as a tag
/// such as `<span data-mark="link" data-href="/u">`. Each becomes the HTML
/// its syntax renders to.
fn tags(html: &str) -> String {
    let mut out = String::new();
    let mut links = Vec::new();
    let mut rest = html;
    while let Some(at) = ["<span", "</span>"].iter().filter_map(|tag| rest.find(tag)).min() {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if let Some(after) = rest.strip_prefix("</span>") {
            out.push_str(if links.pop() == Some(true) { "</a>" } else { "</span>" });
            rest = after;
            continue;
        }
        let end = rest.find('>').map_or(rest.len(), |end| end + 1);
        let (tag, after) = rest.split_at(end);
        rest = after;
        let attrs = data_attrs(tag);
        let get = |key: &str| attrs.iter().find(|(name, _)| name == key).map(|(_, value)| value.as_str());
        if get("mark") == Some("link") {
            out.push_str(&format!("<a href=\"{}\"", get("href").unwrap_or("")));
            if let Some(title) = get("title") {
                out.push_str(&format!(" title=\"{title}\""));
            }
            out.push('>');
            links.push(true);
            continue;
        }
        let Some(atom) = get("atom") else {
            out.push_str(tag);
            links.push(false);
            continue;
        };
        rest = rest.strip_prefix("</span>").unwrap_or(rest);
        let value = |key: &str| get(key).unwrap_or("").to_owned();
        out.push_str(&match atom {
            "mention" => format!("@{}", value("user")),
            "html" => decode(&value("source")),
            "math" => format!("<span class=\"math math-inline\">{}</span>", value("source")),
            "wikilink" => {
                let label = get("label").map_or_else(|| value("target"), str::to_owned);
                format!("<a href=\"{}\">{label}</a>", value("target"))
            }
            "image" => {
                let title = get("title").map(|title| format!(" title=\"{title}\"")).unwrap_or_default();
                format!("<img src=\"{}\" alt=\"{}\"{title} />", value("src"), value("alt"))
            }
            _ => tag.to_owned(),
        });
    }
    out.push_str(rest);
    out
}

/// The `data-` attributes of a tag, values as written.
fn data_attrs(tag: &str) -> Vec<(String, String)> {
    tag.split(" data-")
        .skip(1)
        .filter_map(|attr| {
            let (name, value) = attr.split_once("=\"")?;
            Some((name.to_owned(), value.split('"').next()?.to_owned()))
        })
        .collect()
}

fn decode(value: &str) -> String {
    value.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&")
}

/// HTML shows a run of blanks and line breaks as one blank, and none next
/// to a block. Folio writes blanks it has to keep as references. A code
/// span keeps its line breaks, so CommonMark's rule that takes a blank off
/// both ends does not see the line break.
fn blanks(html: &str) -> String {
    let html = html.replace("&#10;", "\n").replace("&#32;", " ");
    let mut out = String::new();
    let mut rest = html.as_str();
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("<pre><code") {
            let end = rest.find("</pre>").map_or(rest.len(), |end| end + "</pre>".len());
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        } else if c.is_ascii_whitespace() {
            rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
            if !at_block_tag(rest) && !BLOCK_TAGS.iter().any(|tag| ends_with_tag(&out, tag)) {
                out.push(' ');
            }
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out.replace("<code> ", "<code>").replace(" </code>", "</code>")
}

/// Whether `html` ends with a whole tag that starts like `tag`.
fn ends_with_tag(html: &str, tag: &str) -> bool {
    html.ends_with('>') && html.rfind('<').is_some_and(|at| html[at..].starts_with(tag))
}

/// Tight and loose lists are the same, so paragraph tags inside a list
/// item go. The end of one stays as `¶`, to tell two paragraphs from one.
fn paragraphs(html: &str) -> String {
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
            Some("<p>") if depth > 0 => out.push(' '),
            Some("</p>") if depth > 0 => out.push('¶'),
            Some(tag) => out.push_str(tag),
            None => out.push('<'),
        }
        rest = &rest[tag.map_or(1, str::len)..];
    }
    out.push_str(rest);
    out
}

/// The end of the last paragraph in an item says nothing. Bullet lists
/// with different markers are one list, and an item without text is
/// written `- <br>`.
fn lists(html: &str) -> String {
    let mut out = html.replace("¶<", "<").replace("¶ <", "<").replace("</ul><ul>", "");
    let checked = "<input disabled=\"\" type=\"checkbox\" checked=\"\"/>";
    let unchecked = "<input disabled=\"\" type=\"checkbox\"/>";
    for start in ["<li>", checked, unchecked] {
        for empty in [" <br> ", "<br> ", " <br>", "<br>"] {
            out = out.replace(&format!("{start}{empty}"), start);
        }
    }
    out.trim().to_owned()
}

/// Marks are a set, a link included: what counts is which marks each
/// character has, not how the tags nest or split. The tags become the set
/// in braces wherever it changes.
fn marks(html: &str) -> String {
    const TAGS: [(&str, &str); 7] = [
        ("strong", "strong"),
        ("b", "strong"),
        ("em", "em"),
        ("i", "em"),
        ("del", "del"),
        ("s", "del"),
        ("code", "code"),
    ];
    let mut open: BTreeMap<String, usize> = BTreeMap::new();
    let mut link: Option<String> = None;
    let mut shown = Vec::new();
    let mut out = String::new();
    let mut rest = html;
    'chars: while let Some(c) = rest.chars().next() {
        for (tag, mark) in TAGS {
            for (spelling, step) in [(format!("<{tag}>"), 1isize), (format!("</{tag}>"), -1)] {
                if rest.starts_with(&spelling) {
                    let count = open.entry(mark.to_owned()).or_default();
                    *count = count.saturating_add_signed(step);
                    rest = &rest[spelling.len()..];
                    continue 'chars;
                }
            }
        }
        if rest.starts_with("<a ") {
            let end = rest.find('>').map_or(rest.len(), |end| end + 1);
            link = Some(rest[1..end - 1].to_owned());
            rest = &rest[end..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("</a>") {
            link = None;
            rest = after;
            continue;
        }
        let now: Vec<String> = open
            .iter()
            .filter(|(_, count)| **count > 0)
            .map(|(mark, _)| mark.clone())
            .chain(link.clone())
            .collect();
        if now != shown {
            out.push_str(&format!("{{{}}}", now.join("+")));
            shown = now;
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// Pieces of inline Markdown. A lone `$`, `~`, `@` or `!` is left out,
/// since pulldown-cmark reads them otherwise than Folio does on purpose:
/// Folio takes `$1$5` for a price as Pandoc does, a lone `~` for text,
/// `@ann_` for a mention and `![[N]]` for a `!` and a wikilink.
fn inline_piece() -> impl Strategy<Value = String> {
    prop::sample::select(vec![
        "a",
        "b c",
        "word",
        " ",
        "  ",
        "1",
        ".",
        ")",
        "?",
        "#",
        "-",
        "+",
        "|",
        ":",
        "\"",
        "'",
        "*",
        "**",
        "_",
        "`",
        "[",
        "]",
        "(",
        ")",
        "<",
        ">",
        "&",
        "\\",
        "*a*",
        "**b**",
        "_c_",
        "__d__",
        "~~e~~",
        "***f***",
        "*g **h** i*",
        "`code`",
        "``a`b``",
        "$x^2$ ",
        "[[Note]]",
        "[[Note|label]]",
        "@ann ",
        "a@b.c",
        "&amp;",
        "&copy;",
        "&#35;",
        "&#x41;",
        "&lt;b&gt;",
        "\\*",
        "\\_",
        "\\[",
        "\\#",
        "\\\\",
        "<span>",
        "</span>",
        "<b>x</b>",
        "<!-- c -->",
        "<br>",
        "[t](/u)",
        "[t](/u \"ti\")",
        "![alt](p.png)",
        "<https://a.b>",
        "<me@a.b>",
        "https://a.b",
        "\\\n",
        "  \n",
        "\n",
    ])
    .prop_map(str::to_owned)
}

/// One line or a few of inline Markdown.
pub fn arb_inline() -> impl Strategy<Value = String> {
    prop::collection::vec(inline_piece(), 1..8)
        .prop_map(|pieces| pieces.concat().trim().to_owned())
        // "- <br>\n  x" gains a second `<br>` in other apps: an item that
        // opens with an HTML block is written `- <br>` and the block.
        .prop_filter("an item starts with <br>", |text| !text.starts_with("<br>"))
}

fn indent(text: &str, first: &str, rest: &str) -> String {
    let mut out = String::new();
    for (index, line) in text.lines().enumerate() {
        let prefix = if index == 0 { first } else { rest };
        if line.is_empty() {
            out.push_str(prefix.trim_end());
        } else {
            out.push_str(prefix);
            out.push_str(line);
        }
        out.push('\n');
    }
    if text.lines().next().is_none() {
        out.push_str(first.trim_end());
        out.push('\n');
    }
    out
}

fn arb_leaf() -> impl Strategy<Value = String> {
    let cell = "[ab `*_|\\\\]{0,4}|\\[\\[N\\]\\]|\\$x\\$|<b>";
    prop_oneof![
        6 => arb_inline(),
        2 => (1..=6usize, arb_inline()).prop_map(|(level, text)| format!("{} {}", "#".repeat(level), text)),
        1 => (arb_inline(), prop::sample::select(vec!["===", "---"]))
            .prop_map(|(text, line)| format!("{text}\n{line}")),
        1 => prop::sample::select(vec!["---", "***", "___", "- - -"]).prop_map(str::to_owned),
        2 => (prop::sample::select(vec!["```", "~~~", "````"]), "(|rust|a b|mermaid)", "[ab \n`#<>$*-]{0,12}")
            .prop_map(|(fence, info, code)| format!("{fence}{info}\n{code}\n{fence}")),
        1 => "([ab\\\\^_{}=*-][ab \\\\^_{}=*-]{0,4}\n){0,3}".prop_map(|math| format!("$$\n{math}$$")),
        1 => "[ab *]{0,6}".prop_map(|code| format!("    {code}x")),
        1 => prop::sample::select(vec![
            "<div>\nhi *there*\n</div>",
            "<!-- a\n\nb -->",
            "<pre>\n*x*\n\n</pre>",
            "<details>\n<summary>s</summary>\n\nbody\n\n</details>",
            "[^1]: A note",
            "a[^1]\n\n[^1]: n",
            "[ref]: /url \"t\"\n\n[a][ref] and [ref]",
        ])
        .prop_map(str::to_owned),
        1 => (prop::collection::vec(prop::collection::vec(cell, 1..4), 1..4), "(:?-+:?)")
            .prop_map(|(rows, rule)| {
                let width = rows.iter().map(Vec::len).max().unwrap_or(1);
                let line = |cells: &Vec<String>| format!("| {} |", cells.join(" | "));
                let mut out = line(&rows[0]);
                out.push('\n');
                out.push_str(&format!("|{}\n", format!(" {rule} |").repeat(width)));
                for row in &rows[1..] {
                    out.push_str(&line(row));
                    out.push('\n');
                }
                out
            }),
    ]
}

fn join(blocks: Vec<(String, bool)>) -> String {
    let mut out = String::new();
    for (index, (block, blank)) in blocks.iter().enumerate() {
        // Folio reads `$$` only on lines of their own as a formula, see
        // design.md, and pulldown-cmark anywhere in a paragraph.
        let math = block.contains("$$") || blocks[index.saturating_sub(1)].0.contains("$$");
        if index > 0 {
            out.push_str(if *blank || math { "\n\n" } else { "\n" });
        }
        out.push_str(block.trim_end_matches('\n'));
    }
    out
}

fn arb_block() -> impl Strategy<Value = String> {
    arb_leaf().prop_recursive(3, 16, 4, |inner| {
        let children = prop::collection::vec((inner, any::<bool>()), 1..4).prop_map(join);
        prop_oneof![
            2 => children.clone().prop_map(|text| indent(&text, "> ", "> ")),
            1 => (prop::sample::select(vec!["note", "TIP", "warning"]), "( Title| \\*t\\*|-|)", children.clone())
                .prop_map(|(kind, title, body)| {
                    let gap = if body.contains("$$") { "\n\n" } else { "\n" };
                    indent(&format!("[!{kind}]{title}{gap}{body}"), "> ", "> ")
                }),
            3 => (prop::sample::select(vec!["- ", "* ", "+ ", "1. ", "3) ", "10. "]), children.clone())
                .prop_map(|(marker, text)| indent(&text, marker, &" ".repeat(marker.len()))),
            // A box needs text behind it to be a task for pulldown-cmark.
            1 => (prop::sample::select(vec!["- [ ] ", "- [x] "]), children)
                .prop_map(|(marker, text)| indent(&format!("task\n\n{text}"), marker, "  ")),
        ]
    })
}

/// A file that mixes block and inline syntax, nested.
pub fn arb_markdown() -> impl Strategy<Value = String> {
    prop::collection::vec((arb_block(), any::<bool>()), 0..6).prop_map(join)
}
