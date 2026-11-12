use folio_markdown::{ConstructKind, parse_inline, serialize_inline};
use folio_model::{Affinity, Atom, Inline, MarkValue, Marks, Span, mark};
use proptest::prelude::*;

/// Content in a compact form: spans separated by `|`, marks in braces,
/// atoms in angle brackets. `a **b**` reads `a |b{strong}`.
fn show(content: &Inline) -> String {
    let show_marks = |marks: &Marks| {
        if marks.is_empty() {
            return String::new();
        }
        let names: Vec<String> = marks
            .iter()
            .map(|(name, value)| match value {
                MarkValue::On => name.clone(),
                MarkValue::Attrs(attrs) => {
                    let attrs: Vec<String> =
                        attrs.iter().map(|(key, value)| format!("{key}={value}")).collect();
                    format!("{name}({})", attrs.join(" "))
                }
            })
            .collect();
        format!("{{{}}}", names.join(","))
    };
    content
        .spans()
        .iter()
        .map(|span| match span {
            Span::Text { text, marks } => format!("{text}{}", show_marks(marks)),
            Span::Atom { atom, marks } => {
                let attrs: Vec<String> =
                    atom.attrs.iter().map(|(key, value)| format!("{key}={value}")).collect();
                format!("<{} {}>{}", atom.kind, attrs.join(" "), show_marks(marks))
            }
        })
        .collect::<Vec<_>>()
        .join("|")
}

fn parsed(src: &str) -> String {
    show(&parse_inline(src).content)
}

#[test]
fn emphasis_follows_commonmark() {
    let cases = [
        ("plain text", "plain text"),
        ("*foo bar*", "foo bar{em}"),
        ("a * foo bar*", "a * foo bar*"),
        ("foo*bar*", "foo|bar{em}"),
        ("_foo bar_", "foo bar{em}"),
        ("foo_bar_", "foo_bar_"),
        ("snake_case_name", "snake_case_name"),
        ("**foo bar**", "foo bar{strong}"),
        ("** foo bar**", "** foo bar**"),
        ("__foo__", "foo{strong}"),
        ("*foo**bar**baz*", "foo{em}|bar{em,strong}|baz{em}"),
        ("*foo**bar*", "foo**bar{em}"),
        ("***both***", "both{em,strong}"),
        ("**foo*bar**", "foo*bar{strong}"),
        ("*foo **bar** baz*", "foo {em}|bar{em,strong}| baz{em}"),
        ("**a*b****c*", "**a|b{em}|**|c{em}"),
        ("**unclosed", "**unclosed"),
        ("2 * 3 * 4", "2 * 3 * 4"),
        ("~~gone~~", "gone{strike}"),
        ("~single~ ~~~triple~~~", "~single~ ~~~triple~~~"),
        ("*(*x*)*", "(x){em}"),
    ];
    for (src, expected) in cases {
        assert_eq!(parsed(src), expected, "parsing {src:?}");
    }
}

#[test]
fn code_spans_escapes_links_and_atoms() {
    let cases = [
        ("`code`", "code{code}"),
        ("`` a`b ``", "a`b{code}"),
        ("` `", " {code}"),
        ("`unclosed", "`unclosed"),
        ("*a `*` b*", "a {em}|*{code,em}| b{em}"),
        ("`*not em*`", "*not em*{code}"),
        (r"\*not em\*", "*not em*"),
        (r"\a stays", r"\a stays"),
        ("[text](https://x.dev)", "text{link(href=https://x.dev)}"),
        (r#"[text](<a b> "T \" t")"#, r#"text{link(href=a b title=T " t)}"#),
        ("[a *b*](u)", "a {link(href=u)}|b{em,link(href=u)}"),
        ("[a](u(v)w)", "a{link(href=u(v)w)}"),
        ("[a]", "[a]"),
        ("[a](u", "[a](u"),
        ("[](u)", "[](u)"),
        ("[a [b](u) c](v)", "[a |b{link(href=u)}| c](v)"),
        ("[[Note]]", "<wikilink target=Note>"),
        ("[[Note|shown]] x", "<wikilink label=shown target=Note>| x"),
        ("**[[Note]]**", "<wikilink target=Note>{strong}"),
        ("[[]] [[a", "[[]] [[a"),
        ("![alt *text*](img.png \"t\")", "<image alt=alt text src=img.png title=t>"),
        ("![[Embed]]", "!|<wikilink target=Embed>"),
        ("a]b", "a]b"),
    ];
    for (src, expected) in cases {
        assert_eq!(parsed(src), expected, "parsing {src:?}");
    }
}

#[test]
fn constructs_name_their_markers() {
    let parsed = parse_inline(r"a **b** \* [[N]]");
    let summary: Vec<(String, Vec<&str>)> = parsed
        .constructs
        .iter()
        .map(|construct| {
            let kind = match &construct.kind {
                ConstructKind::Mark(name) => name.clone(),
                ConstructKind::Atom(kind) => kind.clone(),
                ConstructKind::Escape => "escape".to_owned(),
            };
            let src = r"a **b** \* [[N]]";
            (kind, construct.markers.iter().map(|range| &src[range.clone()]).collect())
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("strong".to_owned(), vec!["**", "**"]),
            ("escape".to_owned(), vec![r"\"]),
            ("wikilink".to_owned(), vec!["[[N]]"]),
        ]
    );
}

#[test]
fn offsets_map_around_markers() {
    // Buffer:  a **bé** c     content: a bé c
    let parsed = parse_inline("a **bé** c");
    let map = &parsed.map;
    assert_eq!(map.content_len(), 7);
    // Content offset 2 sits between "a " and "b", with the opening marker
    // in between.
    assert_eq!(map.to_buffer(2, Affinity::Before), 2);
    assert_eq!(map.to_buffer(2, Affinity::After), 4);
    assert_eq!(map.to_buffer(5, Affinity::Before), 7);
    assert_eq!(map.to_buffer(5, Affinity::After), 9);
    assert_eq!(map.to_buffer(7, Affinity::After), 11);

    assert_eq!(map.to_content(2), (2, Affinity::Before));
    assert_eq!(map.to_content(3), (2, Affinity::After));
    assert_eq!(map.to_content(4), (2, Affinity::After));
    assert_eq!(map.to_content(7), (5, Affinity::Before));
    assert_eq!(map.to_content(8), (5, Affinity::After));
    assert_eq!(map.to_content(9), (5, Affinity::After));
    assert_eq!(map.to_content(11), (7, Affinity::Before));

    let empty = parse_inline("");
    assert_eq!(empty.map.to_content(0), (0, Affinity::After));
    assert_eq!(empty.map.to_buffer(0, Affinity::Before), 0);
}

fn marks(names: &[&str]) -> Marks {
    names.iter().map(|name| ((*name).to_owned(), MarkValue::On)).collect()
}

fn inline(parts: &[(&str, &[&str])]) -> Inline {
    let mut inline = Inline::new();
    for (text, names) in parts {
        inline.push_text(text, &marks(names));
    }
    inline
}

#[test]
fn serializer_writes_the_plain_form() {
    #[allow(clippy::type_complexity)]
    let cases: [(&[(&str, &[&str])], &str); 9] = [
        (&[("a ", &[]), ("b", &[mark::STRONG]), (" c", &[])], "a **b** c"),
        (&[("x", &[mark::EM, mark::STRONG])], "***x***"),
        (&[("a", &[mark::STRONG]), ("b", &[mark::STRONG, mark::EM])], "**a*b***"),
        (&[("gone", &[mark::STRIKE])], "~~gone~~"),
        (&[("a`b", &[mark::CODE])], "``a`b``"),
        (&[("`", &[mark::CODE])], "`` ` ``"),
        (&[(" x ", &[mark::CODE])], "`  x  `"),
        // Emphasis lets go of the spaces at its edges.
        (&[("a", &[]), (" b ", &[mark::EM]), ("c", &[])], "a *b* c"),
        (&[("snake_case 2 * 3 a]b", &[])], "snake_case 2 * 3 a]b"),
    ];
    for (parts, expected) in cases {
        assert_eq!(serialize_inline(&inline(parts)), expected);
    }
}

#[test]
fn serializer_escapes_only_what_would_parse() {
    assert_eq!(serialize_inline(&Inline::plain("*not em*")), r"\*not em*");
    assert_eq!(serialize_inline(&Inline::plain("[[Note]]")), r"\[[Note]]");
    assert_eq!(serialize_inline(&Inline::plain("`code`")), r"\`code`");
    assert_eq!(serialize_inline(&Inline::plain(r"a\*b")), r"a\\*b");
    assert_eq!(serialize_inline(&Inline::plain("a_b *c")), "a_b *c");
}

#[test]
fn serializer_drops_marks_markdown_cannot_express() {
    // A closing marker between a parenthesis and a letter does not close.
    let content = inline(&[("(a)", &[mark::STRONG]), ("b", &[])]);
    let out = serialize_inline(&content);
    assert_eq!(parse_inline(&out).content, Inline::plain("(a)b"));

    // Marks that cross cannot nest. One side goes.
    let content = inline(&[("a", &[mark::STRONG]), ("b", &[mark::STRONG, mark::EM]), ("c", &[mark::EM])]);
    let out = serialize_inline(&content);
    assert_eq!(parse_inline(&out).content.plain_text(), "abc");

    // A mark this syntax does not know is left out too.
    let content = inline(&[("a", &["highlight"])]);
    assert_eq!(serialize_inline(&content), "a");
}

#[test]
fn links_and_atoms_serialize() {
    let link = |href: &str, title: Option<&str>| {
        let mut attrs = std::collections::BTreeMap::from([("href".to_owned(), href.to_owned())]);
        if let Some(title) = title {
            attrs.insert("title".to_owned(), title.to_owned());
        }
        Marks::from([(mark::LINK.to_owned(), MarkValue::Attrs(attrs))])
    };
    let text = |text: &str, marks: &Marks| {
        let mut inline = Inline::new();
        inline.push_text(text, marks);
        inline
    };
    assert_eq!(
        serialize_inline(&text("site", &link("https://x.dev/a_(b)", None))),
        "[site](https://x.dev/a_(b))"
    );
    assert_eq!(
        serialize_inline(&text("site", &link("a b", Some("say \"hi\"")))),
        r#"[site](<a b> "say \"hi\"")"#
    );
    assert_eq!(serialize_inline(&text("site", &link("", None))), "[site](<>)");

    let mut atoms = Inline::new();
    atoms.push_atom(Atom::new("wikilink").with("target", "A|B").with("label", "see [1]"), &Marks::new());
    atoms.push_atom(Atom::new("image").with("src", "i.png").with("alt", "a *b*"), &Marks::new());
    let out = serialize_inline(&atoms);
    assert_eq!(out, r"[[A\|B|see \[1\]]]![a \*b\*](i.png)");
    assert_eq!(parse_inline(&out).content, atoms);
}

#[test]
fn ordinary_markdown_round_trips_exactly() {
    let sources = [
        "plain text, with punctuation.",
        "a **b** c *d* e ~~f~~ `g`",
        "***both*** and **bold with *emphasis* inside**",
        "*foo**bar**baz*",
        "snake_case_name and 2 * 3 * 4",
        "an \\*escaped\\* star and a \\[bracket]",
        "[link](https://x.dev \"title\") and [**bold** link](<a b>)",
        "[[Note]] and [[Note|label]] and ![alt](i.png)",
        "**unclosed and `unclosed",
        "`` a`b `` and ` `",
        "(*x*) and *(y)*, \"**z**\"",
    ];
    for src in sources {
        let content = parse_inline(src).content;
        let out = serialize_inline(&content);
        assert_eq!(parse_inline(&out).content, content, "{src:?} via {out:?}");
    }
}

/// The parser can read a few things the serializer cannot write back. Here
/// the strikethrough only opens because a closing star stands before it,
/// and that star is gone once the two emphasis runs merge. Such marks drop
/// when the block is next opened and edited.
#[test]
fn some_flanking_cases_do_not_round_trip() {
    let src = "_*a*~~*b~~*_";
    let content = parse_inline(src).content;
    assert_eq!(show(&content), "a{em}|*b{em,strike}|*{em}");
    let reopened = parse_inline(&serialize_inline(&content)).content;
    assert_eq!(show(&reopened), "a*b*{em}");
}

fn arb_marks() -> impl Strategy<Value = Marks> {
    let flags = prop::collection::vec(any::<bool>(), 4);
    (flags, prop::option::of("[a-b()<> \\\\\"]{0,4}")).prop_map(|(flags, href)| {
        let mut marks = Marks::new();
        for (name, on) in [mark::STRONG, mark::EM, mark::STRIKE, mark::CODE].iter().zip(flags) {
            if on {
                marks.insert((*name).to_owned(), MarkValue::On);
            }
        }
        if let Some(href) = href {
            let attrs = std::collections::BTreeMap::from([("href".to_owned(), href)]);
            marks.insert(mark::LINK.to_owned(), MarkValue::Attrs(attrs));
        }
        marks
    })
}

fn arb_atom() -> impl Strategy<Value = Atom> {
    let wikilink =
        ("[a-b |\\[\\]\\\\]{1,4}", prop::option::of("[a-b |\\[\\]\\\\]{1,4}")).prop_map(|(target, label)| {
            let atom = Atom::new("wikilink").with("target", target);
            match label {
                Some(label) => atom.with("label", label),
                None => atom,
            }
        });
    let image = ("[a-b()<> ]{0,4}", "[a-b*\\[\\]!\\\\`]{1,4}")
        .prop_map(|(src, alt)| Atom::new("image").with("src", src).with("alt", alt));
    prop_oneof![wikilink, image]
}

fn arb_inline() -> impl Strategy<Value = Inline> {
    let piece = prop_oneof![
        5 => "[ab *_~`\\[\\]()!\\\\é]{1,5}".prop_map(Ok),
        1 => arb_atom().prop_map(Err),
    ];
    prop::collection::vec((piece, arb_marks()), 0..6).prop_map(|pieces| {
        let mut inline = Inline::new();
        for (piece, marks) in pieces {
            match piece {
                Ok(text) => inline.push_text(&text, &marks),
                Err(atom) => inline.push_atom(atom, &marks),
            }
        }
        inline
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    /// Whatever the marks, serializing never loses or invents characters
    /// and atoms.
    #[test]
    fn serializing_keeps_characters_and_atoms(content in arb_inline()) {
        let out = serialize_inline(&content);
        prop_assert_eq!(parse_inline(&out).content.without_marks(), content.without_marks(), "via {:?}", out);
    }

    /// Whatever was typed, opening the block again keeps every character,
    /// and what it shows then is what it shows from there on.
    #[test]
    fn parsed_content_settles(src in "[ab *_~`\\[\\]()!\\\\|é]{0,24}") {
        let content = parse_inline(&src).content;
        let reopened = parse_inline(&serialize_inline(&content)).content;
        prop_assert_eq!(reopened.without_marks(), content.without_marks(), "{:?}", src);
        prop_assert_eq!(&parse_inline(&serialize_inline(&reopened)).content, &reopened, "{:?}", src);
    }

    /// Serializing settles after one pass.
    #[test]
    fn serializing_is_stable(content in arb_inline()) {
        let once = serialize_inline(&content);
        let twice = serialize_inline(&parse_inline(&once).content);
        prop_assert_eq!(&twice, &once);
    }

    #[test]
    fn offsets_at_unit_edges_map_back(src in "[ab *_~`\\[\\]()!\\\\|é]{0,24}") {
        let parsed = parse_inline(&src);
        for offset in (0..=src.len()).filter(|offset| src.is_char_boundary(*offset)) {
            let (content, affinity) = parsed.map.to_content(offset);
            prop_assert!(content <= parsed.map.content_len());
            let back = parsed.map.to_buffer(content, affinity);
            prop_assert!(src.is_char_boundary(back));
        }
        let mut content = 0;
        for unit in parsed.content.units() {
            let start = parsed.map.to_buffer(content, Affinity::After);
            prop_assert_eq!(parsed.map.to_content(start), (content, Affinity::After));
            content += unit.kind.len();
            let end = parsed.map.to_buffer(content, Affinity::Before);
            prop_assert_eq!(parsed.map.to_buffer(parsed.map.to_content(end).0, parsed.map.to_content(end).1), end);
        }
    }
}
