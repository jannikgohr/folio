//! The inline serializer. It checks its own output with the parser, so the
//! text it returns always parses back to the same characters and atoms.

use std::ops::Range;

use folio_model::{Atom, Inline, MarkValue, Marks, Span, mark};

use super::atom;
use super::parse::{ConstructKind, ParsedInline, parse_inline};

/// Marks that wrap content in an opening and a closing marker, outermost
/// first when several open at the same place and cover the same stretch.
/// Emphasis sits outside strong because that is how `***a***` parses.
const WRAPS: [&str; 4] = [mark::LINK, mark::EM, mark::STRONG, mark::STRIKE];

/// Characters that can start or end syntax in running text.
const SPECIAL: &str = "\\`*_~[]!";

/// Past this many escapes, the serializer keeps them all instead of testing
/// each one.
const MAX_ESCAPE_TRIALS: usize = 256;

/// Write inline content as Markdown.
///
/// The result parses back to the same characters and atoms. Marks that
/// Markdown cannot express at their position are left out, and so are marks
/// and atoms this syntax does not know.
pub fn serialize_inline(content: &Inline) -> String {
    let mut plan = normalize(content);

    // Most text needs no escapes, so try without first.
    let rendered = render(&plan);
    if parse_inline(&rendered.text).content == expected(&plan) {
        return rendered.text;
    }

    for unit in &mut plan {
        unit.escape = matches!(unit.kind, Kind::Char(c) if SPECIAL.contains(c));
    }
    let mut rendered = drop_inexpressible_marks(&mut plan);
    let expected = expected(&plan);

    // With the marks settled, the text may need no escapes after all.
    let escaped: Vec<usize> = (0..plan.len()).filter(|index| plan[*index].escape).collect();
    let mut bare = plan.clone();
    bare.iter_mut().for_each(|unit| unit.escape = false);
    let trial = render(&bare);
    if parse_inline(&trial.text).content == expected {
        return trial.text;
    }

    // Otherwise take back every escape the text parses the same without.
    if escaped.len() <= MAX_ESCAPE_TRIALS {
        // Going backwards leaves the escape on the opening character.
        for index in escaped.into_iter().rev() {
            plan[index].escape = false;
            let trial = render(&plan);
            if parse_inline(&trial.text).content == expected {
                rendered = trial;
            } else {
                plan[index].escape = true;
            }
        }
    }
    rendered.text
}

/// Render the plan, removing marks until the parser reads the output the
/// way the plan means it.
fn drop_inexpressible_marks(plan: &mut [PlanUnit]) -> Rendered {
    loop {
        let rendered = render(plan);
        let parsed = parse_inline(&rendered.text);
        if parsed.content == expected(plan) {
            return rendered;
        }
        // Fix one run at a time, outermost first. A marker that fails to
        // parse can throw off the runs inside it, and those may be fine
        // once it is gone.
        let failed =
            rendered.runs.iter().filter(|run| !recognized(run, &parsed)).min_by_key(|run| run.open.start);
        let Some(run) = failed else {
            if plan.iter().all(|unit| unit.marks.is_empty()) {
                // Only an atom without syntax gets here.
                return rendered;
            }
            plan.iter_mut().for_each(|unit| unit.marks.clear());
            continue;
        };
        // Emphasis cannot start or end at whitespace. If that is the
        // trouble, the mark lets go of the spaces at its edges. Otherwise
        // the whole run goes.
        let units = &plan[run.units.clone()];
        let leading = units.iter().take_while(|unit| unit.is_space()).count();
        let trailing = units[leading..].iter().rev().take_while(|unit| unit.is_space()).count();
        let (start, end) = (run.units.start, run.units.end);
        let drop: Vec<usize> = match leading + trailing {
            0 => (start..end).collect(),
            _ => (start..start + leading).chain(end - trailing..end).collect(),
        };
        for index in drop {
            plan[index].marks.remove(run.name);
        }
    }
}

fn recognized(run: &Run, parsed: &ParsedInline) -> bool {
    parsed.constructs.iter().any(|construct| {
        matches!(&construct.kind, ConstructKind::Mark(name) if name == run.name)
            && construct.markers == [run.open.clone(), run.close.clone()]
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    Char(char),
    Atom(Atom),
}

#[derive(Clone, Debug)]
struct PlanUnit {
    kind: Kind,
    marks: Marks,
    /// Whether to put a backslash in front of the character.
    escape: bool,
}

impl PlanUnit {
    /// Whether the unit is whitespace in running text. A space in a code
    /// span sits behind a backtick, so it does not count.
    fn is_space(&self) -> bool {
        matches!(self.kind, Kind::Char(c) if c.is_whitespace()) && !self.marks.contains_key(mark::CODE)
    }
}

/// Turn content into units that only carry marks this syntax can write.
fn normalize(content: &Inline) -> Vec<PlanUnit> {
    let mut plan = Vec::new();
    for span in content.spans() {
        let mut marks: Marks = span
            .marks()
            .iter()
            .filter(|(name, _)| WRAPS.contains(&name.as_str()) || *name == mark::CODE)
            .map(|(name, value)| {
                // Only links carry a value.
                let value = if name == mark::LINK { value.clone() } else { MarkValue::On };
                (name.clone(), value)
            })
            .collect();
        match span {
            Span::Text { text, .. } => {
                plan.extend(text.chars().map(|c| PlanUnit {
                    kind: Kind::Char(c),
                    marks: marks.clone(),
                    escape: false,
                }));
            }
            Span::Atom { atom, .. } => {
                marks.remove(mark::CODE);
                plan.push(PlanUnit { kind: Kind::Atom(atom.clone()), marks, escape: false });
            }
        }
    }
    plan
}

/// The content the plan stands for.
fn expected(plan: &[PlanUnit]) -> Inline {
    let mut inline = Inline::new();
    for unit in plan {
        match &unit.kind {
            Kind::Char(c) => inline.push_char(*c, &unit.marks),
            Kind::Atom(atom) => inline.push_atom(atom.clone(), &unit.marks),
        }
    }
    inline
}

/// A mark the renderer wrote, with the places of its two markers.
struct Run {
    name: &'static str,
    open: Range<usize>,
    close: Range<usize>,
    units: Range<usize>,
}

struct Rendered {
    text: String,
    runs: Vec<Run>,
}

struct Open<'a> {
    name: &'static str,
    value: &'a MarkValue,
    open: Range<usize>,
    start: usize,
}

fn render(plan: &[PlanUnit]) -> Rendered {
    let mut out = String::new();
    let mut runs = Vec::new();
    let mut stack: Vec<Open<'_>> = Vec::new();

    let close_top = |stack: &mut Vec<Open<'_>>, out: &mut String, runs: &mut Vec<Run>, at: usize| {
        let top = stack.pop().expect("a mark is open");
        let start = out.len();
        match top.name {
            mark::STRONG => out.push_str("**"),
            mark::EM => out.push('*'),
            mark::STRIKE => out.push_str("~~"),
            _ => link_tail(top.value, out),
        }
        runs.push(Run { name: top.name, open: top.open, close: start..out.len(), units: top.start..at });
    };

    let mut index = 0;
    while index < plan.len() {
        let unit = &plan[index];

        // Close the lowest mark that ends here and everything opened inside
        // it. Marks that go on are reopened below.
        let keep = stack
            .iter()
            .position(|open| unit.marks.get(open.name) != Some(open.value))
            .unwrap_or(stack.len());
        while stack.len() > keep {
            close_top(&mut stack, &mut out, &mut runs, index);
        }

        // Open what is missing. The mark that reaches furthest goes outside.
        let mut opening: Vec<(&'static str, &MarkValue, usize)> = WRAPS
            .iter()
            .filter(|name| !stack.iter().any(|open| open.name == **name))
            .filter_map(|name| {
                let value = unit.marks.get(*name)?;
                let reach =
                    plan[index..].iter().take_while(|unit| unit.marks.get(*name) == Some(value)).count();
                Some((*name, value, reach))
            })
            .collect();
        opening.sort_by_key(|(_, _, reach)| std::cmp::Reverse(*reach));
        for (name, value, _) in opening {
            let start = out.len();
            out.push_str(match name {
                mark::STRONG => "**",
                mark::EM => "*",
                mark::STRIKE => "~~",
                _ => "[",
            });
            stack.push(Open { name, value, open: start..out.len(), start: index });
        }

        if unit.marks.contains_key(mark::CODE) {
            let end = index
                + plan[index..]
                    .iter()
                    .take_while(|other| matches!(other.kind, Kind::Char(_)) && other.marks == unit.marks)
                    .count();
            let text: String = plan[index..end]
                .iter()
                .filter_map(|unit| match unit.kind {
                    Kind::Char(c) => Some(c),
                    Kind::Atom(_) => None,
                })
                .collect();
            let (open, close) = code_span(&text, &mut out);
            runs.push(Run { name: mark::CODE, open, close, units: index..end });
            index = end;
            continue;
        }
        match &unit.kind {
            Kind::Char(c) => {
                if unit.escape {
                    out.push('\\');
                }
                out.push(*c);
            }
            Kind::Atom(atom) => match atom_source(atom) {
                Some(source) => out.push_str(&source),
                None => out.push('\u{FFFC}'),
            },
        }
        index += 1;
    }
    while !stack.is_empty() {
        close_top(&mut stack, &mut out, &mut runs, plan.len());
    }
    Rendered { text: out, runs }
}

/// Write a code span and return the ranges of its two markers.
fn code_span(text: &str, out: &mut String) -> (Range<usize>, Range<usize>) {
    // The fence must differ in length from every backtick run inside.
    let mut inner_runs = Vec::new();
    let mut run = 0;
    for c in text.chars().chain([' ']) {
        if c == '`' {
            run += 1;
        } else if run > 0 {
            inner_runs.push(run);
            run = 0;
        }
    }
    let fence = (1..).find(|len| !inner_runs.contains(len)).expect("some length is free");
    // The parser strips one space of padding from each side when both are
    // there. Pad where that keeps the content intact.
    let spaced =
        text.len() >= 2 && text.starts_with(' ') && text.ends_with(' ') && text.bytes().any(|b| b != b' ');
    let pad = if spaced || text.starts_with('`') || text.ends_with('`') { " " } else { "" };

    let start = out.len();
    out.extend(std::iter::repeat_n('`', fence));
    out.push_str(pad);
    let open = start..out.len();
    out.push_str(text);
    let close_start = out.len();
    out.push_str(pad);
    out.extend(std::iter::repeat_n('`', fence));
    (open, close_start..out.len())
}

fn escape(text: &str, special: &str, out: &mut String) {
    for c in text.chars() {
        if special.contains(c) {
            out.push('\\');
        }
        // Line breaks cannot appear inside these constructs.
        out.push(if c == '\n' { ' ' } else { c });
    }
}

/// Write `](destination "title")` for a link value.
fn link_tail(value: &MarkValue, out: &mut String) {
    let attrs = match value {
        MarkValue::Attrs(attrs) => Some(attrs),
        MarkValue::On => None,
    };
    let get = |key: &str| attrs.and_then(|attrs| attrs.get(key)).map(String::as_str);
    out.push_str("](");
    destination(get("href").unwrap_or(""), out);
    title(get("title"), out);
    out.push(')');
}

fn destination(href: &str, out: &mut String) {
    let mut depth = 0i32;
    let balanced = href.chars().all(|c| {
        depth += match c {
            '(' => 1,
            ')' => -1,
            _ => 0,
        };
        depth >= 0
    }) && depth == 0;
    let bare = !href.is_empty()
        && !href.starts_with('<')
        && balanced
        && !href.chars().any(|c| c.is_whitespace() || c.is_control());
    if bare {
        escape(href, "\\", out);
    } else {
        out.push('<');
        escape(href, "\\<>", out);
        out.push('>');
    }
}

fn title(title: Option<&str>, out: &mut String) {
    if let Some(title) = title {
        out.push_str(" \"");
        escape(title, "\\\"", out);
        out.push('"');
    }
}

fn atom_source(atom: &Atom) -> Option<String> {
    let get = |key: &str| atom.attrs.get(key).map(String::as_str);
    let mut out = String::new();
    match atom.kind.as_str() {
        atom::WIKILINK => {
            let target = get("target").filter(|target| !target.is_empty())?;
            out.push_str("[[");
            escape(target, "\\[]|", &mut out);
            if let Some(label) = get("label").filter(|label| !label.is_empty()) {
                out.push('|');
                escape(label, "\\[]", &mut out);
            }
            out.push_str("]]");
        }
        atom::IMAGE => {
            out.push_str("![");
            escape(get("alt").unwrap_or(""), SPECIAL, &mut out);
            out.push_str("](");
            destination(get("src").unwrap_or(""), &mut out);
            title(get("title"), &mut out);
            out.push(')');
        }
        _ => return None,
    }
    Some(out)
}
