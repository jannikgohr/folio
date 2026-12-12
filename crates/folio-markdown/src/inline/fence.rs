//! The text of a code or math block between its fences, and the line of
//! a divider, as the editor shows them while the caret is in the block, so
//! the fences and the line can be edited like any other text.

use super::map::OffsetMap;
use super::parse::{Construct, ConstructKind, ParsedInline, parse_plain};

/// The fences around the text of a block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fence {
    /// A code block with its info string, which starts with its language.
    Code(String),
    /// A math block between two lines of `$$`.
    Math,
}

/// Read a block whose first line opens a fence and whose last line closes
/// it. Returns the fence and the text between the two lines, with offsets
/// counted from the start of `src`, or `None` when the fences are not
/// whole. A backtick fence closes with at least as many backticks, and
/// its info string holds none.
pub fn parse_fenced(src: &str) -> Option<(Fence, ParsedInline)> {
    let (open, rest) = src.split_once('\n')?;
    let start = open.len() + 1;
    let (body, close) = rest.rsplit_once('\n').unwrap_or(("", rest));
    let fence = if open.trim_end() == "$$" {
        (close.trim_end() == "$$").then_some(Fence::Math)?
    } else {
        let mark = open.chars().next().filter(|c| matches!(c, '`' | '~'))?;
        let length = open.chars().take_while(|c| *c == mark).count();
        let info = open[length..].trim();
        let close = close.trim_end();
        let closes = close.len() >= length && close.chars().all(|c| c == mark);
        if length < 3 || !closes || (mark == '`' && info.contains('`')) {
            return None;
        }
        Fence::Code(info.to_owned())
    };
    let mut parsed = parse_plain(body);
    for unit in &mut parsed.map.units {
        unit.src = unit.src.start + start..unit.src.end + start;
    }
    parsed.map = OffsetMap { within: Some(start..start + body.len()), buffer_len: src.len(), ..parsed.map };
    let markers = vec![0..open.len(), src.len() - close.len()..src.len()];
    parsed.constructs.push(Construct { kind: ConstructKind::Fence, range: 0..src.len(), markers });
    Some((fence, parsed))
}

/// Read a divider's line, such as `---` or `* * *`: three or more of one
/// of `-`, `*` and `_`, with blanks between them and at most three spaces
/// in front. The whole line is the marker and stands for no text.
pub fn parse_divider(src: &str) -> Option<ParsedInline> {
    let body = src.trim_start_matches(' ');
    let mark = body.chars().next().filter(|c| matches!(c, '-' | '*' | '_'))?;
    let marks = body.chars().filter(|c| *c == mark).count();
    let rest = body.chars().all(|c| c == mark || c == ' ' || c == '\t');
    if src.len() - body.len() > 3 || marks < 3 || !rest {
        return None;
    }
    let mut parsed = parse_plain("");
    parsed.map.buffer_len = src.len();
    let range = 0..src.len();
    parsed.constructs.push(Construct {
        kind: ConstructKind::Divider,
        range: range.clone(),
        markers: vec![range],
    });
    Some(parsed)
}

/// Write the text of a block between its fences, as [`parse_fenced`]
/// reads it. A code fence is longer than any run of its character in the
/// code, and made of tildes when the info string holds a backtick.
pub fn serialize_fenced(fence: &Fence, text: &str) -> String {
    match fence {
        Fence::Math => format!("$$\n{text}\n$$"),
        Fence::Code(info) => {
            let mark = if info.contains('`') { '~' } else { '`' };
            let (mut longest, mut run) = (0, 0);
            for c in text.chars() {
                run = if c == mark { run + 1 } else { 0 };
                longest = longest.max(run);
            }
            let fence = mark.to_string().repeat(longest.max(2) + 1);
            format!("{fence}{info}\n{text}\n{fence}")
        }
    }
}

#[cfg(test)]
mod tests {
    use folio_model::Affinity;

    use super::*;

    #[test]
    fn fences_read_back_what_they_wrote() {
        let cases = [
            (Fence::Code("rust".into()), "fn main() {}\n"),
            (Fence::Code(String::new()), ""),
            (Fence::Code("a`b".into()), "```"),
            (Fence::Code("md".into()), "```\nx\n````"),
            (Fence::Math, "x^2\n$$\ny"),
        ];
        for (fence, text) in cases {
            let src = serialize_fenced(&fence, text);
            let (read, parsed) = parse_fenced(&src).unwrap();
            assert_eq!((read, parsed.content.plain_text()), (fence, text.to_owned()), "{src}");
        }
    }

    #[test]
    fn a_fence_that_is_not_whole_reads_as_nothing() {
        for src in [
            "```rust\ncode\n``",
            "``\ncode\n```",
            "```a`b\ncode\n```",
            "$$\nx\n$",
            "```rust",
            "~~~\ncode\n```",
        ] {
            assert_eq!(parse_fenced(src), None, "{src}");
        }
        let (fence, parsed) = parse_fenced("```\n```").unwrap();
        assert_eq!((fence, parsed.content.plain_text()), (Fence::Code(String::new()), String::new()));
    }

    #[test]
    fn a_divider_is_three_of_one_mark() {
        for src in ["---", "***", "___", "-----", "- - -", " **  * ", "   ___"] {
            assert!(parse_divider(src).is_some(), "{src}");
        }
        for src in ["--", "--*", "---a", "    ---", "\t---", "", "-- -\n-"] {
            assert_eq!(parse_divider(src), None, "{src}");
        }
    }

    #[test]
    fn places_in_a_fence_go_to_the_text_between_them() {
        let (_, parsed) = parse_fenced("```\n\n```").unwrap();
        assert_eq!(parsed.map.to_buffer(0, Affinity::Before), 4);
        assert_eq!(parsed.map.to_buffer(0, Affinity::After), 4);
        let (_, parsed) = parse_fenced("```rust\nab\n```").unwrap();
        assert_eq!(parsed.map.to_content(2), (0, Affinity::After));
        assert_eq!(parsed.map.to_buffer(2, Affinity::After), 10);
        assert_eq!(parsed.constructs[0].markers, [0..7, 11..14]);
    }
}
