use folio_markdown::{ConstructKind, InlineSyntax, Syntax, parse_inline, serialize_inline};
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
fn tags_are_marks_and_spans_carry_the_rest() {
    let cases = [
        ("<strong>a</strong> <b>b</b>", "a{strong}| |b{strong}"),
        ("<em>a</em><i>b</i>", "ab{em}"),
        ("<del>a</del> <s>b</s>", "a{strike}| |b{strike}"),
        ("<code>a *b*</code>", "a {code}|b{code,em}"),
        ("<em> a </em>", " a {em}"),
        ("<strong>(a)</strong>b", "(a){strong}|b"),
        ("<strong>a<em>b</em></strong><em>c</em>", "a{strong}|b{em,strong}|c{em}"),
        ("*a <strong>b</strong> c*", "a {em}|b{em,strong}| c{em}"),
        (r#"<span data-mark="highlight">a</span>"#, "a{highlight}"),
        (
            r#"<span data-mark="highlight" data-color="red &amp; &quot;blue&quot;">a</span>"#,
            r#"a{highlight(color=red & "blue")}"#,
        ),
        (r#"<span data-mark="link" data-href="a&#10;b">t</span>"#, "t{link(href=a\nb)}"),
        (r#"x<span data-atom="math" data-src="a&lt;b"></span>y"#, "x|<math src=a<b>|y"),
        // What does not pair up, or is not one of these tags, is raw HTML.
        ("<em>unclosed", "<html source=<em>>|unclosed"),
        ("closed</em>", "closed|<html source=</em>>"),
        ("<em></em>", "<html source=<em>>|<html source=</em>>"),
        (
            "<strong>a<em>b</strong>c</em>",
            "a{strong}|<html source=<em>>{strong}|b{strong}|c|<html source=</em>>",
        ),
        ("a < b > c <1>", "a < b > c <1>"),
        ("<em class=\"x\">a</em>", "<html source=<em class=\"x\">>|a|<html source=</em>>"),
        ("<https://a.b/c_d>", "https://a.b/c_d{link(href=https://a.b/c_d)}"),
        ("<me@a.b>", "me@a.b{link(href=mailto:me@a.b)}"),
        ("a &amp; b &#42;c&#x2a; &nope; &", "a & b *c* &nope; &"),
        ("[a](b&amp;c \"&copy;\")", "a{link(href=b&c title=©)}"),
        ("<!-- c -->x<br/>", "<html source=<!-- c -->>|x|<html source=<br/>>"),
        (r"\<em>a</em>", "<em>a|<html source=</em>>"),
        ("`<em>a</em>`", "<em>a</em>{code}"),
        (
            r#"<span data-mark="1x">a</span>"#,
            r#"<html source=<span data-mark="1x">>|a|<html source=</span>>"#,
        ),
        (
            r#"<span data-atom="math">x</span>"#,
            r#"<html source=<span data-atom="math">>|x|<html source=</span>>"#,
        ),
        // An opening tag inside a link cannot close outside it.
        (
            "[a<em>b](u)c</em>",
            "a{link(href=u)}|<html source=<em>>{link(href=u)}|b{link(href=u)}|c|<html source=</em>>",
        ),
    ];
    for (src, expected) in cases {
        assert_eq!(parsed(src), expected.replace("\\n", "\n"), "parsing {src:?}");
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
                ConstructKind::Entity => "entity".to_owned(),
                ConstructKind::HeadingPrefix => "heading".to_owned(),
                ConstructKind::Fence => "fence".to_owned(),
                ConstructKind::Divider => "divider".to_owned(),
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
    let cases: [(&[(&str, &[&str])], &str); 8] = [
        (&[("a ", &[]), ("b", &[mark::STRONG]), (" c", &[])], "a **b** c"),
        (&[("x", &[mark::EM, mark::STRONG])], "***x***"),
        (&[("a", &[mark::STRONG]), ("b", &[mark::STRONG, mark::EM])], "**a*b***"),
        (&[("gone", &[mark::STRIKE])], "~~gone~~"),
        (&[("a`b", &[mark::CODE])], "``a`b``"),
        (&[("`", &[mark::CODE])], "`` ` ``"),
        (&[(" x ", &[mark::CODE])], "`  x  `"),
        (&[("snake_case 2 * 3 a]b a < b", &[])], "snake_case 2 * 3 a]b a < b"),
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
    assert_eq!(serialize_inline(&Inline::plain("<em>not em</em>")), r"\<em>not em\</em>");
}

/// Where the markers cannot say it, a tag does. Nothing is dropped.
#[test]
fn marks_the_markers_cannot_express_become_tags() {
    #[allow(clippy::type_complexity)]
    let cases: [(&[(&str, &[&str])], &str); 6] = [
        // Emphasis markers cannot touch whitespace on the inside.
        (&[("a", &[]), (" b ", &[mark::EM]), ("c", &[])], "a<em> b </em>c"),
        // A closing marker between a parenthesis and a letter does not close.
        (&[("(a)", &[mark::STRONG]), ("b", &[])], "<strong>(a)</strong>b"),
        // Marks that cross cannot nest.
        (
            &[("a", &[mark::STRONG]), ("b", &[mark::STRONG, mark::EM]), ("c", &[mark::EM])],
            "<strong>a*b*</strong>*c*",
        ),
        // The strikethrough only opens here because a star stands before it.
        (&[("a", &[mark::EM]), ("*b", &[mark::EM, mark::STRIKE]), ("*", &[mark::EM])], r"*a<del>*b</del>\**"),
        // A mark without Markdown syntax.
        (&[("a", &["highlight"])], r#"<span data-mark="highlight">a</span>"#),
        (&[("a", &[mark::CODE, mark::EM]), ("b", &[mark::CODE])], "*`a`*`b`"),
    ];
    for (parts, expected) in cases {
        let content = inline(parts);
        let out = serialize_inline(&content);
        assert_eq!(parse_inline(&out).content, content, "via {out:?}");
        assert_eq!(out, expected);
    }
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
    // A destination cannot hold a line break, so the span takes over.
    assert_eq!(
        serialize_inline(&text("site", &link("a\nb", None))),
        r#"<span data-mark="link" data-href="a&#10;b">site</span>"#
    );

    let mut atoms = Inline::new();
    atoms.push_atom(Atom::new("wikilink").with("target", "A|B").with("label", "see [1]"), &Marks::new());
    atoms.push_atom(Atom::new("image").with("src", "i.png").with("alt", "a *b*"), &Marks::new());
    atoms.push_atom(Atom::new("math").with("src", "a<b"), &Marks::new());
    atoms.push_atom(Atom::new("wikilink").with("target", ""), &marks(&[mark::CODE]));
    let out = serialize_inline(&atoms);
    assert_eq!(
        out,
        concat!(
            r"[[A\|B|see \[1\]]]![a \*b\*](i.png)",
            r#"<span data-atom="math" data-src="a&lt;b"></span>"#,
            r#"<code><span data-atom="wikilink" data-target=""></span></code>"#,
        )
    );
    assert_eq!(parse_inline(&out).content, atoms);
}

/// The serializer stops testing spellings one by one on a block with very
/// many marks or special characters. What it writes then is longer and
/// still exact.
#[test]
fn a_block_past_the_trial_limits_is_still_exact() {
    let mut awkward = Inline::new();
    for _ in 0..100 {
        awkward.push_text(" a ", &marks(&[mark::EM]));
        awkward.push_text("x", &Marks::new());
    }
    let out = serialize_inline(&awkward);
    assert!(out.starts_with("<em> a </em>x"));
    assert_eq!(parse_inline(&out).content, awkward);

    let literal = Inline::plain(&"*a* [b] ".repeat(100));
    let out = serialize_inline(&literal);
    assert!(out.starts_with(r"\*a\* \[b\] "));
    assert_eq!(parse_inline(&out).content, literal);
}

/// Content a document cannot hold has no exact spelling. The serializer
/// leaves the invalid parts out and keeps the text.
#[test]
fn invalid_names_are_left_out() {
    let mut content = Inline::new();
    content.push_text("a", &marks(&["not a name"]));
    content.push_atom(Atom::new("no/kind"), &Marks::new());
    assert!(!content.is_valid());
    assert_eq!(serialize_inline(&content), "a\u{FFFC}");
}

#[test]
fn ordinary_markdown_keeps_its_spelling() {
    let sources = [
        "plain text, with punctuation.",
        "a **b** c *d* e ~~f~~ `g`",
        "***both*** and **bold with *emphasis* inside**",
        "*foo**bar**baz*",
        "snake_case_name and 2 * 3 * 4",
        "[link](https://x.dev \"title\") and [**bold** link](<a b>)",
        "[[Note]] and [[Note|label]] and ![alt](i.png)",
        "**unclosed and `unclosed",
        "``a`b`` and ` `",
        "(*x*) and *(y)*, \"**z**\"",
        "a < b and 1 <em 2",
    ];
    for src in sources {
        assert_eq!(serialize_inline(&parse_inline(src).content), src);
    }
}

fn arb_value() -> impl Strategy<Value = MarkValue> {
    prop_oneof![
        3 => Just(MarkValue::On),
        1 => prop::collection::btree_map("(href|title|k)", "[a-b()<>&; \\\\\"\n]{0,4}", 1..3)
            .prop_map(MarkValue::Attrs),
    ]
}

fn arb_marks() -> impl Strategy<Value = Marks> {
    let name =
        prop::sample::select(vec![mark::STRONG, mark::EM, mark::STRIKE, mark::CODE, mark::LINK, "note"]);
    let link = prop::option::of((
        "([a-b()<> \\\\\"&;#1]{0,4}|https://a.b|mailto:a@b.c)",
        prop::option::of("[a-b\" \\\\&;]{0,3}"),
    ));
    (prop::collection::btree_map(name, arb_value(), 0..4), link).prop_map(|(marks, link)| {
        let mut marks: Marks = marks.into_iter().map(|(name, value)| (name.to_owned(), value)).collect();
        // A well-formed link, more often than chance would give one.
        if let Some((href, title)) = link {
            let mut attrs = std::collections::BTreeMap::from([("href".to_owned(), href)]);
            if let Some(title) = title {
                attrs.insert("title".to_owned(), title);
            }
            marks.insert(mark::LINK.to_owned(), MarkValue::Attrs(attrs));
        }
        marks
    })
}

fn arb_atom() -> impl Strategy<Value = Atom> {
    let wikilink = ("[a-b |\\[\\]\\\\\n]{0,4}", prop::option::of("[a-b |\\[\\]\\\\]{0,4}")).prop_map(
        |(target, label)| {
            let atom = Atom::new("wikilink").with("target", target);
            match label {
                Some(label) => atom.with("label", label),
                None => atom,
            }
        },
    );
    let image = ("[a-b()<> ]{0,4}", prop::option::of("[a-b*\\[\\]!\\\\`<]{0,4}")).prop_map(|(src, alt)| {
        let atom = Atom::new("image").with("src", src);
        match alt {
            Some(alt) => atom.with("alt", alt),
            None => atom,
        }
    });
    let other = (
        "(math|wikilink|image|html|mention|tag)",
        prop::collection::btree_map(
            "(source|user|name|[a-c])",
            "(<br>|</em>|bob|a.b|x\\^2|\\$|a \\$ b|[a-b<>&\"$ ]{0,3})",
            0..3,
        ),
    )
        .prop_map(|(kind, attrs)| Atom { kind, attrs });
    prop_oneof![wikilink, image, other]
}

fn arb_inline() -> impl Strategy<Value = Inline> {
    let piece = prop_oneof![
        5 => "[ab *_~`\\[\\]()!<>/&;#1\\\\é\n]{1,5}".prop_map(Ok),
        1 => "(&amp;|&#42;|<br>|<em>|</em>|<!-- c -->|https://a.b|a@b.c|<https://a.b>|\\\\\\|)".prop_map(Ok),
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

/// Text as someone might type it, tags included.
const TYPED: &str = concat!(
    "([ab *_~`\\[\\]()!\\\\|é<>/&;#1]|<em>|</em>|<strong>|</strong>|<code>|</code>|</span>",
    "|&amp;|&NotEqualTilde;|&#x41;|<br>|<!-- c -->|<https://a.b>|<a@b.c>|<a href=\"x\">",
    "|@a|@|a@b|@a.b.|\\\\@|\\$|\\$a\\$|\\$ |\\\\\\$|5",
    "|<span data-mark=\"note\">|<span data-mark=\"note\" data-k=\"a&amp;\">",
    "|<span data-atom=\"math\" data-src=\"x\"></span>){0,24}",
);

proptest! {
    #![proptest_config(ProptestConfig {
        cases: std::env::var_os("PROPTEST_CASES").map_or(2000, |_| ProptestConfig::default().cases),
        ..ProptestConfig::default()
    })]

    /// The rule the block buffer rests on: whatever content a document
    /// holds, writing it and reading it back gives the same content.
    #[test]
    fn serializing_then_parsing_is_the_identity(content in arb_inline()) {
        prop_assert!(content.is_valid());
        let out = serialize_inline(&content);
        prop_assert_eq!(parse_inline(&out).content, content, "via {:?}", out);
    }

    /// The same with other rules: none, one an extension brings, and one
    /// that answers nonsense.
    #[test]
    fn any_syntax_is_exact(content in arb_inline(), which in 0..3usize) {
        let syntax = [Syntax::core(), Syntax::standard().with(Hashtags), Syntax::core().with(Broken)][which].clone();
        let out = syntax.serialize_inline(&content);
        prop_assert_eq!(syntax.parse_inline(&out).content, content, "via {:?}", out);
    }

    #[test]
    fn typed_text_survives_reopening_in_any_syntax(src in TYPED, which in 0..3usize) {
        let syntax = [Syntax::core(), Syntax::standard().with(Hashtags), Syntax::core().with(Broken)][which].clone();
        let content = syntax.parse_inline(&src).content;
        prop_assert!(content.is_valid());
        let out = syntax.serialize_inline(&content);
        prop_assert_eq!(syntax.parse_inline(&out).content, content, "{:?} via {:?}", src, out);
    }

    /// Whatever was typed, opening the block again shows the same content.
    #[test]
    fn typed_text_survives_reopening(src in TYPED) {
        let content = parse_inline(&src).content;
        prop_assert!(content.is_valid());
        let out = serialize_inline(&content);
        prop_assert_eq!(parse_inline(&out).content, content, "{:?} via {:?}", src, out);
    }

    #[test]
    fn offsets_at_unit_edges_map_back(src in TYPED) {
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

/// Closing runs with nothing to close must not make the parser look back
/// over the whole text for each of them.
#[test]
fn many_unmatched_markers_parse_in_linear_time() {
    let start = std::time::Instant::now();
    for pattern in ["a* ", "a_ ", "a** ", "a~~ ", "*a ", "a*** b"] {
        let src = pattern.repeat(40_000);
        let parsed = parse_inline(&src);
        assert_eq!(parsed.content, Inline::plain(&src), "{pattern:?} is all text");
    }
    // Quadratic time would take minutes here, even with optimizations.
    assert!(start.elapsed().as_secs() < 20, "took {:?}", start.elapsed());
}

#[test]
fn an_at_sign_in_front_of_a_name_is_a_mention() {
    let cases = [
        ("@alice", "<mention user=alice>"),
        ("hi @bob-2.", "hi |<mention user=bob-2>|."),
        ("(@a_b) **@c**", "(|<mention user=a_b>|) |<mention user=c>{strong}"),
        // Inside a word it is an email address or the like.
        ("mail@example.com", "mail@example.com"),
        ("@ alone, @- and @", "@ alone, @- and @"),
        (r"\@alice", "@alice"),
        ("`@alice`", "@alice{code}"),
    ];
    for (src, expected) in cases {
        assert_eq!(parsed(src), expected, "parsing {src:?}");
    }
    let mut mention = Inline::new();
    mention.push_atom(Atom::new("mention").with("user", "alice"), &Marks::new());
    assert_eq!(serialize_inline(&mention), "@alice");
    // Text that only looks like a mention is escaped, and a mention that
    // would run into the next word is written the long way.
    assert_eq!(serialize_inline(&Inline::plain("@alice")), r"\@alice");
    mention.push_text("x", &Marks::new());
    assert_eq!(serialize_inline(&mention), r#"<span data-atom="mention" data-user="alice"></span>x"#);
}

/// `#name`: what an extension might add.
struct Hashtags;

impl InlineSyntax for Hashtags {
    fn starts(&self) -> &str {
        "#"
    }

    fn read(&self, src: &str, at: usize) -> Option<(Atom, usize)> {
        let name = &src[at + 1..];
        let len = name.find(|c: char| !c.is_alphanumeric()).unwrap_or(name.len());
        (len > 0).then(|| (Atom::new("tag").with("name", &name[..len]), at + 1 + len))
    }

    fn write(&self, atom: &Atom) -> Option<String> {
        (atom.kind == "tag").then(|| format!("#{}", atom.attrs.get("name").map_or("", String::as_str)))
    }
}

/// A rule that keeps none of its promises.
struct Broken;

impl InlineSyntax for Broken {
    fn starts(&self) -> &str {
        "*é\\<"
    }

    fn read(&self, src: &str, at: usize) -> Option<(Atom, usize)> {
        match src.as_bytes()[at] {
            // Ends where it starts, inside a character, and past the end.
            b'*' => Some((Atom::new("star"), at)),
            b'<' if src[at..].starts_with("<é") => Some((Atom::new("cut"), at + 2)),
            b'<' if src[at..].starts_with("<b") => Some((Atom::new("no name"), at + 2)),
            b'<' => Some((Atom::new("far"), src.len() + 1)),
            _ => None,
        }
    }

    fn write(&self, atom: &Atom) -> Option<String> {
        Some(format!("*{}*", atom.kind))
    }
}

#[test]
fn rules_add_syntax_and_the_core_has_none() {
    let core = Syntax::core();
    assert_eq!(core.parse_inline("[[a]] @bob").content, Inline::plain("[[a]] @bob"));
    let mut link = Inline::new();
    link.push_atom(Atom::new("wikilink").with("target", "a"), &Marks::new());
    assert_eq!(serialize_inline(&link), "[[a]]");
    assert_eq!(core.serialize_inline(&link), "<span data-atom=\"wikilink\" data-target=\"a\"></span>");
    // Without the rule an at sign needs no backslash.
    assert_eq!(core.serialize_inline(&Inline::plain("@bob")), "@bob");
    assert_eq!(serialize_inline(&Inline::plain("@bob")), "\\@bob");

    let tags = Syntax::standard().with(Hashtags);
    let parsed = tags.parse_inline("see #rust and [[a]]");
    let kinds: Vec<&str> = parsed
        .content
        .spans()
        .iter()
        .filter_map(|span| match span {
            Span::Atom { atom, .. } => Some(atom.kind.as_str()),
            Span::Text { .. } => None,
        })
        .collect();
    assert_eq!(kinds, ["tag", "wikilink"]);
    assert_eq!(tags.serialize_inline(&parsed.content), "see #rust and [[a]]");
    // Text that the rule would read is escaped, and only there.
    assert_eq!(tags.serialize_inline(&Inline::plain("#1 # x")), "\\#1 # x");
    assert_eq!(serialize_inline(&Inline::plain("#1 # x")), "#1 # x");
}
