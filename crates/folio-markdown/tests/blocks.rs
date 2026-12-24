use std::collections::BTreeMap;

use folio_markdown::{SaveError, attr, canonical, export, export_checked, import, load, save};
use std::sync::Arc;

use folio_model::{
    Atom, AttrValue, Block, Doc, Inline, MarkValue, Marks, Origin, Parent, Schema, kind, mark,
};
use proptest::prelude::*;
use pulldown_cmark::{Event, Options, Parser, Tag};

fn marks(names: &[&str]) -> Marks {
    names.iter().map(|name| ((*name).to_owned(), MarkValue::On)).collect()
}

fn p(text: &str) -> Block {
    Block::new(kind::PARAGRAPH).text(Inline::plain(text))
}

fn item(text: &str) -> Block {
    Block::new(kind::LIST_ITEM).text(Inline::plain(text))
}

fn numbered(text: &str) -> Block {
    item(text).attr(attr::ORDERED, true)
}

fn heading(level: i64, text: &str) -> Block {
    Block::new(kind::HEADING).attr(attr::LEVEL, level).text(Inline::plain(text))
}

fn code(info: &str, text: &str) -> Block {
    let block = Block::new(kind::CODE_BLOCK).text(Inline::plain(text));
    if info.is_empty() { block } else { block.attr(attr::INFO, info) }
}

fn opaque(text: &str) -> Block {
    Block::new(kind::OPAQUE).text(Inline::plain(text))
}

/// A table from its alignment and the texts of its cells, row by row.
fn table(align: &str, rows: &[&[&str]]) -> Block {
    let cell = |text: &&str| Block::new(kind::TABLE_CELL).text(Inline::plain(text));
    let row = |cells: &&[&str]| Block::new(kind::TABLE_ROW).children(cells.iter().map(cell).collect());
    let block = Block::new(kind::TABLE).children(rows.iter().map(row).collect());
    if align.is_empty() { block } else { block.attr(attr::ALIGN, align) }
}

fn quote(children: Vec<Block>) -> Block {
    Block::new(kind::QUOTE).children(children)
}

/// A file in Folio's own style and the blocks it stands for. Each case
/// must hold in both directions.
#[test]
fn files_and_blocks_match() {
    let cases: Vec<(&str, Vec<Block>)> = vec![
        ("", vec![]),
        ("one\n\ntwo\n", vec![p("one"), p("two")]),
        ("line\nbreak\n", vec![p("line\nbreak")]),
        ("# Title\n\n###### Deep\n\n##\n", vec![heading(1, "Title"), heading(6, "Deep"), heading(2, "")]),
        ("<br>\n\na\n\n<br>\n", vec![p(""), p("a"), p("")]),
        ("---\n\na\n", vec![Block::new(kind::DIVIDER), p("a")]),
        (
            "---\ntitle: x\n---\n\na\n",
            vec![Block::new(kind::FRONTMATTER).text(Inline::plain("title: x")), p("a")],
        ),
        ("```rust\nfn x() {}\n\n```\n", vec![code("rust", "fn x() {}\n")]),
        ("```\n```\n", vec![code("", "")]),
        ("````\n```\n````\n", vec![code("", "```")]),
        ("~~~a`b\nx\n~~~\n", vec![code("a`b", "x")]),
        ("- a\n- b\n", vec![item("a"), item("b")]),
        ("- a\n  - b\n    - c\n- d\n", vec![item("a").child(item("b").child(item("c"))), item("d")]),
        ("1. a\n2. b\n", vec![numbered("a"), numbered("b")]),
        ("3. a\n4. b\n", vec![numbered("a").attr(attr::START, 3i64), numbered("b")]),
        (
            "1. a\n\n7) b\n8) c\n\n1. d\n",
            vec![
                numbered("a"),
                numbered("b").attr(attr::START, 7i64),
                numbered("c"),
                numbered("d").attr(attr::START, 1i64),
            ],
        ),
        ("- a\n\n1. b\n\n- c\n", vec![item("a"), numbered("b"), item("c")]),
        (
            "- [ ] open\n- [x] done\n- [ ] <br>\n- plain\n",
            vec![
                item("open").attr(attr::CHECKED, false),
                item("done").attr(attr::CHECKED, true),
                item("").attr(attr::CHECKED, false),
                item("plain"),
            ],
        ),
        ("- <br>\n- a\n", vec![item(""), item("a")]),
        (
            "- a\n\n  para\n\n  ```\n  x\n  ```\n- b\n",
            vec![item("a").child(p("para")).child(code("", "x")), item("b")],
        ),
        ("- <br>\n\n  para\n", vec![item("").child(p("para"))]),
        ("- a\n\n  2. b\n", vec![item("a").child(numbered("b").attr(attr::START, 2i64))]),
        ("- a\n\n  - <br>\n", vec![item("a").child(item(""))]),
        ("10. a\n    - b\n", vec![numbered("a").attr(attr::START, 10i64).child(item("b"))]),
        // pulldown-cmark reads a nested item's first line of dashes, colons
        // and pipes, marker included, as the line below a table's head.
        ("- )|~\n\n  - |:\n    ~\n", vec![item(")|~").child(item("|:\n~"))]),
        ("- a|b\n\n  - |-\n    c\n", vec![item("a|b").child(item("|-\nc"))]),
        ("> - a|b\n>\n>   - |:\n>     c\n", vec![quote(vec![item("a|b").child(item("|:\nc"))])]),
        ("- a|b\n  - c\n    |-\n", vec![item("a|b").child(item("c\n|-"))]),
        ("> a\n> b\n>\n> - c\n>   d\n", vec![quote(vec![p("a\nb"), item("c\nd")])]),
        (">\n", vec![quote(vec![])]),
        ("> > a\n", vec![quote(vec![quote(vec![p("a")])])]),
        ("<div>\nhi\n</div>\n\na\n", vec![opaque("<div>\nhi\n</div>"), p("a")]),
        ("[^1]: A note\n    on two lines\n", vec![opaque("[^1]: A note\n    on two lines")]),
        ("| a | b |\n| --- | --- |\n| 1 | 2 |\n", vec![table("", &[&["a", "b"], &["1", "2"]])]),
        ("| a | b | c |\n| :--- | :---: | ---: |\n", vec![table("lcr", &[&["a", "b", "c"]])]),
        ("| a |  |\n| --- | --- |\n|  |  |\n", vec![table("", &[&["a", ""], &["", ""]])]),
        (
            "> - x\n>\n>   | a |\n>   | --- |\n>   | b |\n",
            vec![quote(vec![item("x").child(table("", &[&["a"], &["b"]]))])],
        ),
    ];
    for (markdown, blocks) in cases {
        assert_eq!(import(markdown), blocks, "importing {markdown:?}");
        assert_eq!(export(&blocks), markdown, "exporting {markdown:?}");
        assert_eq!(export_checked(&blocks).as_deref(), Ok(markdown));
    }
}

/// Text that looks like block syntax is escaped so that it stays text.
#[test]
fn text_that_looks_like_a_block_is_escaped() {
    let cases = [
        ("# not a heading", r"\# not a heading"),
        ("#hashtag and C#", "#hashtag and C#"),
        ("- not an item", r"\- not an item"),
        ("-not an item", "-not an item"),
        ("1. not an item", r"1\. not an item"),
        ("1.5 is a number", "1.5 is a number"),
        ("> not a quote", r"\> not a quote"),
        ("---", r"\---"),
        ("a\n---", "a\n\\---"),
        ("a\n===", "a\n\\==="),
        ("```", r"\```"),
        ("    not code", "&#32;   not code"),
        ("trailing ", "trailing&#32;"),
        ("a\n\nb", "a\n&#10;b"),
        ("a\n  b", "a\n&#32; b"),
        ("[label]: /url", r"\[label]: /url"),
        ("<div>", r"\<div>"),
        ("AT&T &amp; co", r"AT&T \&amp; co"),
        ("a\n# b\n- c\n1) d", "a\n\\# b\n\\- c\n1\\) d"),
    ];
    for (text, markdown) in cases {
        assert_eq!(export(&[p(text)]), format!("{markdown}\n"), "exporting {text:?}");
        assert_eq!(import(markdown), vec![p(text)], "importing {markdown:?}");
    }
    assert_eq!(export(&[heading(2, "a\nb #")]), "## a&#10;b \\#\n");
    assert_eq!(export(&[item("[ ] not a task")]), "- \\[ ] not a task\n");
    assert_eq!(export(&[item("[x] task").attr(attr::CHECKED, true)]), "- [x] [x] task\n");
}

fn strikes(markdown: &str) -> bool {
    Parser::new_ext(markdown, Options::ENABLE_STRIKETHROUGH)
        .any(|event| matches!(event, Event::Start(Tag::Strikethrough)))
}

/// Folio forms no link around an autolink, CommonMark apps do. A save
/// keeps the escape that stops them.
#[test]
fn a_saved_bracket_links_only_where_folio_does() {
    let blocks = import("\\[<https://a.b>\n\\[t](/u)\n");
    let saved = export(&blocks);
    assert_eq!(import(&saved), blocks, "{saved:?}");
    let links = Parser::new_ext(&saved, Options::empty())
        .filter(|event| matches!(event, Event::Start(Tag::Link { .. })))
        .count();
    assert_eq!(links, 1, "{saved:?}");
}

/// A footnote is kept as its source, with every line behind the first
/// indented as far as it was inside its containers.
#[test]
fn a_footnote_keeps_its_continuation_lines() {
    let cases = [
        (
            "- > [^1]: A note\n  >\n  >     x\n",
            vec![item("").child(quote(vec![opaque("[^1]: A note\n\n    x")]))],
        ),
        ("  [^1]: n\n\n        x\n", vec![opaque("[^1]: n\n\n        x")]),
        ("- [^1]: n\n\n          x\n", vec![item("").child(opaque("[^1]: n\n\n        x"))]),
        (
            "> - [^1]: n\n>\n>           x\n",
            vec![quote(vec![item("").child(opaque("[^1]: n\n\n        x"))])],
        ),
    ];
    for (markdown, blocks) in cases {
        assert_eq!(import(markdown), blocks, "reading {markdown:?}");
        assert_eq!(import(&export(&blocks)), blocks, "writing {markdown:?}");
    }
}

/// A lazy line of a footnote in a nested quote continues the footnote's
/// paragraph. A save writes it with its full prefix, which must not turn it
/// into a block of the footnote.
#[test]
fn a_lazy_line_of_a_footnote_stays_text_when_saved() {
    let events = |markdown: &str| -> Vec<Event<'static>> {
        Parser::new_ext(markdown, Options::ENABLE_FOOTNOTES | Options::ENABLE_TABLES)
            .map(Event::into_static)
            .collect()
    };
    for markdown in [
        "> > [^1]: A note\n>     * x",
        "> > [^1]: A note\n>     # x",
        "> > [^1]: A note\n>     ```",
        "> > [^1]: > A note\n>       - x",
        "> > - a\n> >\n> >   [^1]: A note\n>       * x",
        "> > [^1]: A note\n> > b\n>     * x",
    ] {
        let saved = export(&import(markdown));
        assert_eq!(events(&saved), events(markdown), "{markdown:?} saved as {saved:?}");
    }
}

/// GFM apps read a pair of single tildes as strikethrough, Folio as text.
/// A save escapes a tilde only where such an app would pair it, and none
/// that would stop them striking what Folio strikes.
#[test]
fn saved_tildes_strike_only_where_folio_does() {
    let files = [
        "about ~5 minutes\n",
        "~/notes and ~/code\n",
        "~~gone~~ ~\n",
        "x~~~y\n",
        "~~e~~~~e~~\n",
        "~~e~~~~e~~\\\\.\n",
    ];
    for file in files {
        assert_eq!(export(&import(file)), file);
    }
    assert_eq!(export(&import("\\~a~\n")), "\\~a~\n");
    // cmark-gfm strikes inside a word, pulldown-cmark does not.
    assert!(export(&[p("a~b~c")]).contains("\\~"));
    for file in ["\\~a~", "~\\~~x", "a ~b~ c ~d", "~~a~ b~", "~~~rust\n~~~"] {
        let blocks = import(file);
        let saved = export(&blocks);
        assert_eq!(import(&saved), blocks, "{saved:?}");
        assert!(!strikes(&saved), "{file:?} saved as {saved:?}");
    }
}

/// What other tools write differently comes out in Folio's style.
#[test]
fn import_normalizes() {
    let cases = [
        ("Title\n=====\n\nSub\n---\n", "# Title\n\n## Sub\n"),
        ("# Closed ##\n", "# Closed\n"),
        ("* a\n* b\n\n+ c\n", "- a\n- b\n- c\n"),
        ("- a\n\n- b\n", "- a\n- b\n"),
        ("1. a\n1. b\n1. c\n", "1. a\n2. b\n3. c\n"),
        ("    indented\n    code\n", "```\nindented\ncode\n```\n"),
        ("***\n", "---\n"),
        ("a\r\nb\r\n", "a\nb\n"),
        ("> lazy\ncontinuation\n", "> lazy\n> continuation\n"),
        ("-   wide\n    marker\n", "- wide\n  marker\n"),
        ("[a][ref] and [ref]\n\n[ref]: /url \"t\"\n", "[a](/url \"t\") and [ref](/url \"t\")\n"),
        ("a &copy; b\n", "a © b\n"),
        ("- [ ]\n", "- [ ] <br>\n"),
        ("-\n- a\n", "- <br>\n- a\n"),
        ("[^1]: see [ref]\n\n[ref]: /url\n", "[^1]: see [ref](/url)\n"),
        (
            "> [^1]: [a][r], [r][] and ![i][R]\n\n[r]: </u v> \"t\"\n",
            "> [^1]: [a](</u v> \"t\"), [r](</u v> \"t\") and ![i](</u v> \"t\")\n",
        ),
        ("- <?\n\nx\n", "- <br>\n\n  <?\n\nx\n"),
        ("- <!-- a\n\nx\n", "- <br>\n\n  <!-- a\n\nx\n"),
    ];
    for (markdown, normalized) in cases {
        let blocks = import(markdown);
        assert_eq!(export(&blocks), normalized, "normalizing {markdown:?}");
        assert_eq!(import(normalized), blocks, "reading back {normalized:?}");
    }
}

#[test]
fn table_cells_hold_inline_content_on_one_line() {
    // A pipe in a cell is escaped, also inside code, and read back.
    let blocks = import("| a \\| b | `x\\|y` |\n|---|---|\n| **c** | [[N\\|label]] |\n");
    let cells: Vec<String> = blocks[0]
        .children
        .iter()
        .flat_map(|row| &row.children)
        .map(|cell| folio_markdown::serialize_inline(&cell.text))
        .collect();
    assert_eq!(cells, ["a | b", "`x|y`", "**c**", "[[N|label]]"]);
    assert_eq!(export(&blocks), "| a \\| b | `x\\|y` |\n| --- | --- |\n| **c** | [[N\\|label]] |\n");

    // What a cell cannot hold as it is gets a spelling that fits a line.
    let odd = table("", &[&["two\nlines", " padded ", "back\\|slash"]]);
    let markdown = export(std::slice::from_ref(&odd));
    assert_eq!(markdown, "| two&#10;lines | &#32;padded&#32; | back\\\\\\|slash |\n| --- | --- | --- |\n");
    assert_eq!(import(&markdown), vec![odd]);

    // Rows of different lengths are filled up, as the file would read back.
    let ragged = table("r", &[&["a", "b"], &["c"]]);
    assert_eq!(export(std::slice::from_ref(&ragged)), "| a | b |\n| ---: | --- |\n| c |  |\n");
    assert_eq!(canonical(&[ragged]), [table("r-", &[&["a", "b"], &["c", ""]])]);
    // Text that looks like a table stays a paragraph.
    assert_eq!(export(&[p("a | b\n- | -")]), "a | b\n\\- | -\n");
    assert_eq!(export(&[p("| a |\n|---|")]), "| a |\n\\|---|\n");
}

#[test]
fn inline_content_comes_through_the_inline_parser() {
    let blocks = import("> - **bold** and [[Note]]\n>   `code\n>   span`\n");
    let mut text = Inline::new();
    text.push_text("bold", &marks(&[mark::STRONG]));
    text.push_text(" and ", &Marks::new());
    text.push_atom(Atom::new("wikilink").with("target", "Note"), &Marks::new());
    text.push_text("\n", &Marks::new());
    text.push_text("code\nspan", &marks(&[mark::CODE]));
    assert_eq!(blocks, vec![quote(vec![Block::new(kind::LIST_ITEM).text(text)])]);
    assert_eq!(export(&blocks), "> - **bold** and [[Note]]\n>   `code\n>   span`\n");
    // A line inside backticks can start a block, and then the code is a tag.
    let mut text = Inline::new();
    text.push_text("a\n# b", &marks(&[mark::CODE]));
    assert_eq!(export(&[Block::new(kind::PARAGRAPH).text(text)]), "<code>a\n\\# b</code>\n");
}

/// A formula on lines of its own is a block, and one in a line of text
/// is a part of that text.
#[test]
fn math_is_a_block_or_a_part_of_a_line() {
    let math = |text: &str| Block::new(kind::MATH).text(Inline::plain(text));
    let cases = [
        ("$$\nx^2\n$$\n", vec![math("x^2")]),
        ("$$\n\\frac{a}{b}\n= c\n$$\n", vec![math("\\frac{a}{b}\n= c")]),
        ("$$\n$$\n", vec![math("")]),
        ("a\n\n$$\nx\n$$\n\nb\n", vec![p("a"), math("x"), p("b")]),
        ("- a\n\n  $$\n  x\n  $$\n", vec![item("a").child(math("x"))]),
        ("> $$\n> x\n> $$\n", vec![quote(vec![math("x")])]),
    ];
    for (file, blocks) in cases {
        assert_eq!(import(file), blocks, "{file:?}");
        assert_eq!(export_checked(&blocks).unwrap(), file);
    }
    // In a line of text a formula is an atom, and a price is a price.
    let text = import("so $x^2$ costs $5 and $10\n");
    let atoms: Vec<_> = text[0]
        .text
        .spans()
        .iter()
        .filter_map(|span| match span {
            folio_model::Span::Atom { atom, .. } => Some((atom.kind.as_str(), atom.attrs["source"].as_str())),
            folio_model::Span::Text { .. } => None,
        })
        .collect();
    assert_eq!(atoms, [("math", "x^2")]);
    assert_eq!(export_checked(&text).unwrap(), "so $x^2$ costs $5 and $10\n");
    // Text that would read as a formula is escaped, and a formula whose
    // lines would read as something else goes between tags.
    assert_eq!(export_checked(&[p("$$\nx\n$$")]).unwrap(), "\\$$\nx\n$$\n");
    assert_eq!(export_checked(&[p("$a$")]).unwrap(), "\\$a$\n");
    for formula in ["a\n\nb", "- a", "a\n---", "$$", " x"] {
        let blocks = [math(formula)];
        assert_eq!(import(&export_checked(&blocks).unwrap()), blocks, "{formula:?}");
    }
}

/// Ported from the task list tests of mindstream-notes: a box with
/// nothing behind it is a task without text.
#[test]
fn an_empty_task_item_is_a_task() {
    let task = |checked: bool, text: &str| item(text).attr(attr::CHECKED, checked);
    assert_eq!(import("- [ ]"), [task(false, "")]);
    assert_eq!(import("- [x]"), [task(true, "")]);
    assert_eq!(import("- [X]"), [task(true, "")]);
    // Blanks behind the box change nothing.
    assert_eq!(import("- [ ]  "), [task(false, "")]);
    // A box someone escaped is text.
    assert_eq!(import("- \\[ ]"), [item("[ ]")]);
    assert_eq!(import("- [ ] a"), [task(false, "a")]);
    assert_eq!(import("- a\n  - [ ]"), [item("a").child(task(false, ""))]);
    // And every one of them is written the way it reads.
    for file in ["- [ ] <br>\n", "- [x] <br>\n", "- \\[ ]\n", "- [ ] a\n", "- a\n\n  - [ ] <br>\n"] {
        assert_eq!(export_checked(&import(file)).unwrap(), file);
    }
}

/// Milkdown writes an empty task before a code block in a broken form,
/// so mindstream checks that Folio does not.
#[test]
fn an_empty_task_item_before_a_code_block() {
    let task = |checked: bool| item("").attr(attr::CHECKED, checked);
    let code = || code("js", "let a = 1;");
    for (checked, box_) in [(true, "[x]"), (false, "[ ]")] {
        // A box alone on its line, then a blank line, ends the item, as it
        // does in pulldown-cmark and on GitHub: the code is not the item's
        // even when it is indented.
        for indent in ["", "  "] {
            let file = format!("- {box_}\n\n{indent}```js\n{indent}let a = 1;\n{indent}```\n");
            assert_eq!(import(&file), [task(checked), code()], "{file:?}");
        }
        let after = format!("- {box_} <br>\n\n```js\nlet a = 1;\n```\n");
        assert_eq!(export_checked(&[task(checked), code()]).unwrap(), after);
        // Inside the item.
        let inside = format!("- {box_} <br>\n\n  ```js\n  let a = 1;\n  ```\n");
        assert_eq!(export_checked(&[task(checked).child(code())]).unwrap(), inside);
        assert_eq!(import(&inside), [task(checked).child(code())]);
        let tight = format!("- {box_}\n  ```js\n  let a = 1;\n  ```\n");
        assert_eq!(import(&tight), [task(checked).child(code())]);
    }
}

/// A block Markdown has no syntax for is written between two tags, with
/// Markdown inside.
#[test]
fn other_blocks_are_spelled_as_tags() {
    let callout = Block::new("callout")
        .attr("tone", "warn \"now\"")
        .attr("level", 2i64)
        .attr("open", true)
        .text(Inline::plain("Take *care*"))
        .child(p("a"))
        .child(item("b"));
    let file = "<div data-block=\"callout\" data-text data-level=2 data-open=true data-tone=\"warn &quot;now&quot;\">\n\nTake \\*care*\n\na\n\n- b\n\n</div>\n";
    assert_eq!(export_checked(std::slice::from_ref(&callout)).unwrap(), file);
    assert_eq!(import(file), [callout]);

    // An attribute without a place in the syntax of a known kind, at any
    // depth.
    let colored = p("a").attr("color", "red");
    let file = "> b\n>\n> <div data-block=\"paragraph\" data-text data-color=\"red\">\n>\n> a\n>\n> </div>\n";
    let blocks = [quote(vec![p("b"), colored])];
    assert_eq!(export_checked(&blocks).unwrap(), file);
    assert_eq!(import(file), blocks);

    // Plain text of several lines stands in a fence.
    let math = Block::new("diagram").text(Inline::plain("a_1 *\n  b*"));
    let file = "<div data-block=\"diagram\" data-text>\n\n```\na_1 *\n  b*\n```\n\n</div>\n";
    assert_eq!(export_checked(std::slice::from_ref(&math)).unwrap(), file);
    assert_eq!(import(file), [math]);

    // An opaque block whose text is no HTML block any more, and one that
    // would be taken for a tag of this spelling.
    for text in ["just text", "</div>", "<div data-block=\"x\">"] {
        let blocks = [opaque(text), p("a")];
        assert_eq!(import(&export_checked(&blocks).unwrap()), blocks);
    }

    // A tag without its partner is an HTML block as before.
    assert_eq!(import("<div data-block=\"x\">\n\na\n"), [opaque("<div data-block=\"x\">"), p("a")]);
    assert_eq!(import("a\n\n</div>\n"), [p("a"), opaque("</div>")]);
}

/// The check that guards a save names the block Markdown cannot hold: one
/// whose kind or attribute has a name that fits in no tag.
#[test]
fn the_check_reports_what_markdown_cannot_hold() {
    let unnamed = Block::new("my callout").text(Inline::plain("x"));
    assert_eq!(export_checked(&[p("a"), unnamed]).unwrap_err().path, [1]);
    let extra = p("a").attr("text color", "red");
    assert_eq!(export_checked(&[quote(vec![p("b"), extra])]).unwrap_err().path, [0, 1]);
}

#[test]
fn canonical_form_drops_what_says_nothing() {
    let blocks = [
        Block::new(kind::HEADING).text(Inline::plain("a")),
        numbered("b").attr(attr::START, 1i64),
        item("c").attr(attr::ORDERED, false).attr(attr::START, 4i64),
        code("", "d").attr(attr::INFO, ""),
    ];
    assert_eq!(canonical(&blocks), [heading(1, "a"), numbered("b"), item("c"), code("", "d")]);
    assert!(export_checked(&blocks).is_ok());
}

fn arb_text() -> impl Strategy<Value = Inline> {
    let piece = prop_oneof![
        6 => "[ab1 \n#>+=.)*_`~<&;:|\\[\\]\\\\-]{1,5}".prop_map(Ok),
        1 => prop::sample::select(vec![
            "<div>", "</div>", "<br>", "<!-- c -->", "---", "```", "1. ", "- ", "[ ] ", "[x] ", "&amp;", "&#10;", "    ",
            "\n\n", "https://a.b", "<https://a.b>", "[a]: b", "[^1]: b", "***", "===", "<span>", "a|b\n-|-",
        ])
        .prop_map(|text| Ok(text.to_owned())),
        1 => prop_oneof![
            Just(Atom::new("wikilink").with("target", "N")),
            Just(Atom::new("html").with("source", "<br>")),
            Just(Atom::new("html").with("source", "<div>")),
            Just(Atom::new("html").with("source", "<a\nb>")),
            Just(Atom::new("math").with("src", "x")),
        ]
        .prop_map(Err),
    ];
    let names = prop::collection::btree_set(
        prop::sample::select(vec![mark::STRONG, mark::EM, mark::STRIKE, mark::CODE, "note"]),
        0..3,
    );
    let link = prop::option::weighted(0.15, "(https://a.b|a b|x)");
    prop::collection::vec((piece, names, link), 0..5).prop_map(|pieces| {
        let mut inline = Inline::new();
        for (piece, names, link) in pieces {
            let mut marks: Marks = names.into_iter().map(|name| (name.to_owned(), MarkValue::On)).collect();
            if let Some(href) = link {
                marks.insert(
                    mark::LINK.to_owned(),
                    MarkValue::Attrs(BTreeMap::from([("href".to_owned(), href)])),
                );
            }
            match piece {
                Ok(text) => inline.push_text(&text, &marks),
                Err(atom) => inline.push_atom(atom, &marks),
            }
        }
        inline
    })
}

fn arb_plain() -> impl Strategy<Value = Inline> {
    "[ab \n`~#<>-]{0,8}".prop_map(|text| Inline::plain(&text))
}

fn arb_block() -> impl Strategy<Value = Block> {
    let leaf = prop_oneof![
        4 => arb_text().prop_map(|text| Block::new(kind::PARAGRAPH).text(text)),
        2 => (1..=6i64, arb_text())
            .prop_map(|(level, text)| Block::new(kind::HEADING).attr(attr::LEVEL, level).text(text)),
        1 => Just(Block::new(kind::DIVIDER)),
        1 => "[ab \n$\\\\^_{}=-]{0,8}".prop_map(|text| Block::new(kind::MATH).text(Inline::plain(&text))),
        2 => (arb_plain(), "(|rust|a b|c`d|~~~)").prop_map(|(text, info)| {
            let block = Block::new(kind::CODE_BLOCK).text(text);
            if info.is_empty() { block } else { block.attr(attr::INFO, info.as_str()) }
        }),
        1 => prop::sample::select(vec!["<div>\nx\n</div>", "<!-- c -->", "[^1]: n\n    m", "<pre>\n\n</pre>"])
            .prop_map(opaque),
    ];
    let cells = prop::collection::vec(prop::collection::vec(arb_text(), 1..4), 1..4);
    let leaf = prop_oneof![
        8 => leaf,
        1 => (cells, "[lcr-]{0,3}").prop_map(|(rows, align)| {
            let row = |cells: Vec<Inline>| {
                let cells = cells.into_iter().map(|text| Block::new(kind::TABLE_CELL).text(text)).collect();
                Block::new(kind::TABLE_ROW).children(cells)
            };
            let block = Block::new(kind::TABLE).children(rows.into_iter().map(row).collect());
            if align.is_empty() { block } else { block.attr(attr::ALIGN, align.as_str()) }
        }),
    ];
    leaf.prop_recursive(4, 24, 4, |inner| {
        let children = prop::collection::vec(inner, 0..4);
        // Any kind with any attributes, text and children: what an
        // extension may bring, and known kinds used against their syntax.
        let kinds = vec![
            "callout",
            kind::PARAGRAPH,
            kind::HEADING,
            kind::LIST_ITEM,
            kind::QUOTE,
            kind::CODE_BLOCK,
            kind::MATH,
            kind::DIVIDER,
            kind::TABLE,
            kind::TABLE_ROW,
            kind::TABLE_CELL,
            kind::FRONTMATTER,
            kind::OPAQUE,
        ];
        let value = prop_oneof![
            "[a\"<& \n1-]{0,4}".prop_map(AttrValue::Str),
            any::<bool>().prop_map(AttrValue::Bool),
            (-3..1200i64).prop_map(AttrValue::Int),
        ];
        let attrs = prop::collection::btree_map(
            "(tone|text|block|level|ordered|start|checked|info|align)",
            value,
            0..3,
        );
        let other =
            (prop::sample::select(kinds), attrs, prop_oneof![arb_text(), arb_plain()], children.clone())
                .prop_map(|(kind, attrs, text, children)| {
                    let mut block = Block::new(kind).text(text).children(children);
                    block.attrs = attrs;
                    block
                });
        prop_oneof![
            2 => other,
            1 => children.clone().prop_map(quote),
            3 => (
                arb_text(),
                prop::option::of(prop::option::of(0..1200i64)),
                prop::option::of(any::<bool>()),
                children
            )
                .prop_map(|(text, ordered, checked, children)| {
                    let mut block = Block::new(kind::LIST_ITEM).text(text).children(children);
                    if let Some(start) = ordered {
                        block = block.attr(attr::ORDERED, true);
                        if let Some(start) = start {
                            block = block.attr(attr::START, start);
                        }
                    }
                    if let Some(checked) = checked {
                        block = block.attr(attr::CHECKED, checked);
                    }
                    block
                }),
        ]
    })
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: std::env::var_os("PROPTEST_CASES").map_or(600, |_| ProptestConfig::default().cases),
        ..ProptestConfig::default()
    })]

    /// Whatever the blocks are, the file written for them reads back as
    /// the same blocks.
    #[test]
    fn export_then_import_is_the_identity(blocks in prop::collection::vec(arb_block(), 0..5)) {
        let markdown = export(&blocks);
        prop_assert_eq!(import(&markdown), canonical(&blocks), "via {:?}", markdown);
        // Writing the same blocks again gives the same file.
        prop_assert_eq!(export(&import(&markdown)), markdown);
    }

    /// Import takes any text, and what it makes of it survives a save.
    #[test]
    fn any_file_settles_after_one_save(
        markdown in "([ab \n#>+=.)*_`~<&;:|\\[\\]\\\\-]|    |\n\n|- |1. |> |```\n|---\n|<div>|\\[a\\]: b\n|\\[\\^1\\]: n\n|\\[ \\] |<br>|\\|-\\||\\| a \\|\n|-\\|-\n|\\$\\$\n|\\$|<div data-block=\"x\">\n|<div data-block=\"y\" data-text data-a=1>\n|</div>\n){0,24}"
    ) {
        let blocks = import(&markdown);
        prop_assert_eq!(&canonical(&blocks), &blocks, "import gives canonical blocks");
        let saved = export(&blocks);
        prop_assert_eq!(import(&saved), blocks, "{:?} saved as {:?}", markdown, saved);
    }
}

#[test]
fn attribute_values_have_the_expected_types() {
    let blocks = import("## h\n\n3. [x] a\n\n```rs\n```\n");
    assert_eq!(blocks[0].attrs[attr::LEVEL], AttrValue::Int(2));
    assert_eq!(blocks[1].attrs[attr::ORDERED], AttrValue::Bool(true));
    assert_eq!(blocks[1].attrs[attr::START], AttrValue::Int(3));
    assert_eq!(blocks[1].attrs[attr::CHECKED], AttrValue::Bool(true));
    assert_eq!(blocks[2].attrs[attr::INFO], AttrValue::Str("rs".to_owned()));
}

#[test]
fn a_save_that_would_lose_something_keeps_the_old_file() {
    let dir = std::env::temp_dir().join(format!("folio-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("note.md");

    let blocks = vec![heading(1, "Title"), item("a").child(p("b"))];
    save(&path, &blocks).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "# Title\n\n- a\n\n  b\n");
    assert_eq!(load(&path).unwrap(), blocks);

    let unknown = vec![p("new"), Block::new("my callout")];
    let error = save(&path, &unknown).unwrap_err();
    assert!(matches!(error, SaveError::Export(ref error) if error.path == [1]), "{error}");
    assert_eq!(load(&path).unwrap(), blocks, "the file is untouched");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no temporary file is left");

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_file_goes_through_a_document_unchanged() {
    let markdown =
        "---\ntitle: x\n---\n\n# Title\n\n- [x] **done**\n  1. sub\n\n> quote\n\n```rs\ncode\n```\n";
    let mut doc = Doc::new(Arc::new(Schema::core()));
    doc.edit(Origin::System, |edit| {
        for block in import(markdown) {
            edit.insert_tree(Parent::Root, u32::MAX, &block).unwrap();
        }
    });
    let tree = doc.tree();
    assert!(tree.is_valid(doc.schema()));
    assert_eq!(export_checked(&tree.to_blocks()).as_deref(), Ok(markdown));
}
