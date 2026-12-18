//! The inline syntax that is not CommonMark: what an extension, or Folio
//! itself, adds to the parser and the serializer.

use std::fmt;
use std::sync::{Arc, LazyLock};

use folio_model::{Atom, is_name};

use super::atom;

/// A spelling for an atom, such as `[[target]]` for a wikilink.
///
/// The parser asks [`read`](Self::read) at every character from
/// [`starts`](Self::starts) that is not inside code, before it looks for
/// Markdown there. The serializer asks [`write`](Self::write) for each
/// atom and reads the answer back. An answer that does not read as the
/// same atom is not used, and the atom is written as a span instead, so a
/// syntax can refuse an atom or get one wrong without harm to a file.
///
/// Both functions must give the same answer for the same input.
pub trait InlineSyntax: Send + Sync {
    /// The characters the syntax can start with: ASCII punctuation other
    /// than the backslash. Text that holds one of them may be written with
    /// a backslash in front, which is how it stays text.
    fn starts(&self) -> &str;

    /// Read the syntax at byte `at` of `src`, the source of one block.
    /// Returns the atom and the offset behind its source.
    fn read(&self, src: &str, at: usize) -> Option<(Atom, usize)>;

    /// The source for `atom`, or `None` when the atom is of another kind
    /// or has nothing this syntax can spell.
    fn write(&self, atom: &Atom) -> Option<String>;
}

/// The inline syntax of a document: CommonMark and Folio's tags, plus the
/// registered [`InlineSyntax`] rules. Cheap to clone.
#[derive(Clone)]
pub struct Syntax(Arc<Rules>);

struct Rules {
    rules: Vec<Arc<dyn InlineSyntax>>,
    /// Whether a rule starts with this ASCII character.
    starts: [bool; 128],
    /// Every character that can start or end syntax in running text.
    special: String,
    /// Lookup table for `special` (both `starts` and Markdown `SPECIAL` bytes).
    special_bytes: [bool; 128],
}

/// Characters that can start or end Markdown in running text.
const SPECIAL: &str = "\\`*_~[]!<&";

const fn special_table() -> [bool; 128] {
    let mut table = [false; 128];
    let bytes = SPECIAL.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        table[bytes[i] as usize] = true;
        i += 1;
    }
    table
}

static STANDARD: LazyLock<Syntax> = LazyLock::new(|| Syntax::standard_with(true));

impl Syntax {
    /// Markdown and nothing else.
    pub fn core() -> Self {
        Syntax(Arc::new(Rules {
            rules: Vec::new(),
            starts: [false; 128],
            special: SPECIAL.to_owned(),
            special_bytes: special_table(),
        }))
    }

    /// What the functions without a syntax of their own use, and the
    /// default: [`Wikilinks`], [`Mentions`] and [`Math`].
    pub fn standard() -> Self {
        STANDARD.clone()
    }

    /// The standard syntax, with or without [`Mentions`].
    pub fn standard_with(mentions: bool) -> Self {
        let syntax = Syntax::core().with(Wikilinks);
        let syntax = if mentions { syntax.with(Mentions) } else { syntax };
        syntax.with(Math)
    }

    pub(crate) fn standard_ref() -> &'static Syntax {
        &STANDARD
    }

    /// Add a rule. Rules are asked in the order they were added, and the
    /// first that reads or writes something wins.
    pub fn with(self, rule: impl InlineSyntax + 'static) -> Self {
        let mut rules = self.0.rules.clone();
        let (mut starts, mut special, mut special_bytes) =
            (self.0.starts, self.0.special.clone(), self.0.special_bytes);
        for c in rule.starts().chars().filter(|c| c.is_ascii_punctuation() && *c != '\\') {
            starts[c as usize] = true;
            special_bytes[c as usize] = true;
            if !special.contains(c) {
                special.push(c);
            }
        }
        rules.push(Arc::new(rule));
        Syntax(Arc::new(Rules { rules, starts, special, special_bytes }))
    }

    /// The characters to escape when text must not be read as syntax.
    pub(crate) fn special(&self) -> &str {
        &self.0.special
    }

    /// Whether `byte` can start or end inline syntax in this [`Syntax`].
    #[inline]
    pub(crate) fn is_special_byte(&self, byte: u8) -> bool {
        byte < 128 && self.0.special_bytes[byte as usize]
    }

    /// Whether `c` can start or end inline syntax in this [`Syntax`].
    #[inline]
    pub(crate) fn is_special_char(&self, c: char) -> bool {
        c.is_ascii() && self.0.special_bytes[c as usize]
    }

    /// Whether `text` contains any byte that can start or end inline syntax.
    #[inline]
    pub(crate) fn has_special(&self, text: &str) -> bool {
        let table = &self.0.special_bytes;
        text.bytes().any(|b| b < 128 && table[b as usize])
    }

    /// Ask the rules about the byte at `at`. An answer that names no valid
    /// atom or ends nowhere is no answer.
    pub(crate) fn read(&self, src: &str, at: usize) -> Option<(Atom, usize)> {
        let byte = *src.as_bytes().get(at)?;
        if !self.0.starts.get(byte as usize).copied().unwrap_or(false) {
            return None;
        }
        self.0.rules.iter().filter(|rule| rule.starts().as_bytes().contains(&byte)).find_map(|rule| {
            let (atom, end) = rule.read(src, at)?;
            let valid = end > at
                && src.is_char_boundary(end)
                && is_name(&atom.kind)
                && atom.attrs.keys().all(|key| is_name(key));
            valid.then_some((atom, end))
        })
    }

    pub(crate) fn write(&self, atom: &Atom) -> Option<String> {
        self.0.rules.iter().find_map(|rule| rule.write(atom))
    }
}

impl Default for Syntax {
    fn default() -> Self {
        Syntax::standard()
    }
}

impl fmt::Debug for Syntax {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Syntax")
            .field("rules", &self.0.rules.len())
            .field("special", &self.0.special)
            .finish()
    }
}

/// Put a backslash in front of every character of `text` that is in
/// `special`.
pub(crate) fn escape(text: &str, special: &str, out: &mut String) {
    for c in text.chars() {
        if special.contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
}

/// `[[target]]` and `[[target|label]]`: the atom `wikilink` with `target`
/// and, when there is one, `label`.
pub struct Wikilinks;

impl InlineSyntax for Wikilinks {
    fn starts(&self) -> &str {
        "["
    }

    fn read(&self, src: &str, at: usize) -> Option<(Atom, usize)> {
        let body = src.get(at..)?.strip_prefix("[[")?;
        // The target, then the label once a pipe has been seen.
        let (mut target, mut label) = (String::new(), None::<String>);
        let mut chars = body.char_indices().peekable();
        while let Some((offset, c)) = chars.next() {
            let in_label = label.is_some();
            let part = label.as_mut().unwrap_or(&mut target);
            match c {
                '\\' => match chars.peek() {
                    Some(&(_, next)) if matches!(next, '\\' | '[' | ']' | '|') => {
                        part.push(next);
                        chars.next();
                    }
                    _ => part.push('\\'),
                },
                ']' => {
                    if !matches!(chars.peek(), Some(&(_, ']'))) || target.is_empty() {
                        return None;
                    }
                    let mut atom = Atom::new(atom::WIKILINK).with("target", target);
                    if let Some(label) = label.filter(|label| !label.is_empty()) {
                        atom = atom.with("label", label);
                    }
                    return Some((atom, at + 2 + offset + 2));
                }
                '[' | '\n' => return None,
                '|' if !in_label => label = Some(String::new()),
                c => part.push(c),
            }
        }
        None
    }

    fn write(&self, atom: &Atom) -> Option<String> {
        if atom.kind != atom::WIKILINK {
            return None;
        }
        let mut out = String::from("[[");
        escape(atom.attrs.get("target")?, "\\[]|", &mut out);
        if let Some(label) = atom.attrs.get("label") {
            out.push('|');
            escape(label, "\\[]", &mut out);
        }
        out.push_str("]]");
        Some(out)
    }
}

/// `@name` at the start of a word: the atom `mention` with `user`. The
/// name is made of letters, digits, `_`, `-` and `.`. An `@` inside a word
/// is an email address or the like.
pub struct Mentions;

impl InlineSyntax for Mentions {
    fn starts(&self) -> &str {
        "@"
    }

    fn read(&self, src: &str, at: usize) -> Option<(Atom, usize)> {
        let before = src[..at].chars().next_back();
        if !before.is_none_or(|c| c.is_whitespace() || "([{\"'>*_~".contains(c)) {
            return None;
        }
        let name = &src[at + 1..];
        let len = name
            .char_indices()
            .find(|(_, c)| !(c.is_alphanumeric() || "_-.".contains(*c)))
            .map_or(name.len(), |(at, _)| at);
        // A dot or a dash at the end is punctuation behind the name.
        let name = name[..len].trim_end_matches(['.', '-']);
        let starts_right = name.chars().next().is_some_and(char::is_alphanumeric);
        (starts_right && name.chars().count() <= 64)
            .then(|| (Atom::new(atom::MENTION).with("user", name), at + 1 + name.len()))
    }

    fn write(&self, atom: &Atom) -> Option<String> {
        (atom.kind == atom::MENTION).then(|| atom.attrs.get("user").map(|user| format!("@{user}")))?
    }
}

/// `$x^2$`: the atom `math` with the LaTeX between the dollar signs as
/// `source`.
///
/// Prices are not formulas. As in Pandoc, the opening sign has no blank
/// behind it, the closing one has none in front and no digit behind, and
/// the formula stays on one line. `\$` inside is a dollar sign of the
/// formula.
pub struct Math;

impl InlineSyntax for Math {
    fn starts(&self) -> &str {
        "$"
    }

    fn read(&self, src: &str, at: usize) -> Option<(Atom, usize)> {
        let body = &src[at + 1..];
        if body.starts_with(|c: char| c.is_whitespace() || c == '$') {
            return None;
        }
        let mut escaped = false;
        for (offset, c) in body.char_indices() {
            match c {
                '\n' => return None,
                '$' if !escaped => {
                    let source = &body[..offset];
                    let closes = !source.ends_with(char::is_whitespace)
                        && !body[offset + 1..].starts_with(|c: char| c.is_ascii_digit() || c == '$');
                    return closes
                        .then(|| (Atom::new(atom::MATH).with("source", source), at + 1 + offset + 1));
                }
                _ => {}
            }
            escaped = c == '\\' && !escaped;
        }
        None
    }

    fn write(&self, atom: &Atom) -> Option<String> {
        let source = atom.attrs.get("source").filter(|_| atom.kind == atom::MATH && atom.attrs.len() == 1)?;
        Some(format!("${source}$"))
    }
}
