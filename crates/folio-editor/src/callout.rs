//! Callouts: a quote whose first line starts with `[!type]`, as Obsidian
//! and GitHub write them.
//!
//! The document keeps an ordinary quote with the marker as text in its
//! first paragraph, so a file reads the same in every other app. Drawing
//! the quote as a callout is up to the views, and both ask this module.

use std::ops::Range;

use folio_markdown::ParsedInline;
use folio_model::UnitKind;

use crate::look::{Decoration, Look};

/// The first line of a callout, in the Markdown of its quote's first
/// paragraph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Callout {
    /// The type, in lower case.
    pub kind: String,
    /// `[!type]` and the fold sign behind it, if any. Folio does not fold,
    /// but keeps the sign for other apps.
    pub marker: Range<usize>,
    /// The rest of the first line. `None` when it is blank, and the
    /// callout shows its type as its title.
    pub title: Option<Range<usize>>,
    /// Where the first line ends.
    pub line_end: usize,
}

/// The color of a callout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Info,
    Accent,
    Success,
    Warning,
    Danger,
    Neutral,
}

impl Tone {
    pub fn name(self) -> &'static str {
        match self {
            Tone::Info => "info",
            Tone::Accent => "accent",
            Tone::Success => "success",
            Tone::Warning => "warning",
            Tone::Danger => "danger",
            Tone::Neutral => "neutral",
        }
    }
}

/// The known types, with their color and their icon by its Lucide name.
const KINDS: [(&str, Tone, &str); 27] = [
    ("note", Tone::Info, "pencil"),
    ("info", Tone::Info, "info"),
    ("todo", Tone::Info, "circle-check"),
    ("abstract", Tone::Info, "clipboard-list"),
    ("summary", Tone::Info, "clipboard-list"),
    ("tldr", Tone::Info, "clipboard-list"),
    ("tip", Tone::Accent, "flame"),
    ("hint", Tone::Accent, "flame"),
    ("important", Tone::Accent, "flame"),
    ("example", Tone::Accent, "list"),
    ("success", Tone::Success, "check"),
    ("check", Tone::Success, "check"),
    ("done", Tone::Success, "check"),
    ("question", Tone::Warning, "circle-question-mark"),
    ("help", Tone::Warning, "circle-question-mark"),
    ("faq", Tone::Warning, "circle-question-mark"),
    ("warning", Tone::Warning, "triangle-alert"),
    ("caution", Tone::Warning, "triangle-alert"),
    ("attention", Tone::Warning, "triangle-alert"),
    ("failure", Tone::Danger, "x"),
    ("fail", Tone::Danger, "x"),
    ("missing", Tone::Danger, "x"),
    ("danger", Tone::Danger, "zap"),
    ("error", Tone::Danger, "zap"),
    ("bug", Tone::Danger, "bug"),
    ("quote", Tone::Neutral, "quote"),
    ("cite", Tone::Neutral, "quote"),
];

impl Callout {
    fn known(&self) -> Option<&(&'static str, Tone, &'static str)> {
        KINDS.iter().find(|(kind, ..)| *kind == self.kind)
    }

    /// An unknown type looks like a note, as in Obsidian.
    pub fn tone(&self) -> Tone {
        self.known().map_or(Tone::Info, |(_, tone, _)| *tone)
    }

    /// The icon of a known type, by its Lucide name.
    pub fn icon(&self) -> Option<&'static str> {
        self.known().map(|(.., icon)| *icon)
    }

    /// The title a callout without one shows: `my-type` reads "My type".
    pub fn default_title(&self) -> String {
        let words = self.kind.replace(['-', '_'], " ");
        let mut chars = words.chars();
        chars.next().map(|first| first.to_ascii_uppercase().to_string() + chars.as_str()).unwrap_or_default()
    }

    /// How the first line looks. While the selection touches the line the
    /// marker shows and a missing title stays empty. Away from it, a known
    /// type shows its icon instead.
    pub fn decorate(&self, selection: Option<Range<usize>>) -> Vec<Decoration> {
        let touched = selection.is_some_and(|selection| selection.start <= self.line_end);
        let marker = self.marker.clone();
        let look = match self.icon() {
            Some(icon) if !touched => Look::Icon(icon.to_owned()),
            _ => Look::Marker,
        };
        let title = match &self.title {
            Some(title) => Some(Decoration { range: title.clone(), look: Look::Title }),
            None if touched => None,
            None => Some(Decoration {
                range: marker.end..marker.end,
                look: Look::DefaultTitle(self.default_title()),
            }),
        };
        [Some(Decoration { range: marker, look }), title].into_iter().flatten().collect()
    }
}

/// The callout that a quote's first paragraph starts, from its Markdown
/// and the parse of it.
pub fn header(source: &str, parsed: &ParsedInline) -> Option<Callout> {
    let rest = source.strip_prefix("[!")?;
    let name =
        rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')).unwrap_or(rest.len());
    let kind = &rest[..name];
    if !kind.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut end = 2 + name;
    if !source[end..].starts_with(']') {
        return None;
    }
    end += 1;
    if source[end..].starts_with(['+', '-']) {
        end += 1;
    }
    // Anything else behind the bracket, such as `:`, makes it other syntax.
    if !source[end..].chars().next().is_none_or(char::is_whitespace) {
        return None;
    }
    // Each character of the marker is plain text that stands for itself:
    // not escaped, not code and not a link.
    let units = parsed.content.units();
    let plain = units.len() >= end
        && units.iter().zip(parsed.map.sources()).take(end).enumerate().all(|(at, (unit, from))| {
            matches!(unit.kind, UnitKind::Char(_)) && unit.marks.is_empty() && *from == (at..at + 1)
        });
    if !plain {
        return None;
    }
    let line_end = source[end..].find('\n').map_or(source.len(), |at| end + at);
    let title = (!source[end..line_end].trim().is_empty()).then_some(end..line_end);
    Some(Callout { kind: kind.to_ascii_lowercase(), marker: 0..end, title, line_end })
}

#[cfg(test)]
mod tests {
    use folio_markdown::parse_inline;

    use super::*;

    fn callout(source: &str) -> Option<Callout> {
        header(source, &parse_inline(source))
    }

    #[test]
    fn a_marker_at_the_start_makes_a_callout_with_the_rest_of_the_line_as_title() {
        let found = callout("[!WARNING]- Mind the gap\nThe body.").unwrap();
        assert_eq!(found.kind, "warning");
        assert_eq!(found.marker, 0..11);
        assert_eq!(found.title, Some(11..24));
        assert_eq!((found.tone(), found.icon()), (Tone::Warning, Some("triangle-alert")));
        let bare = callout("[!my-type]\nThe body.").unwrap();
        assert_eq!((&bare.title, bare.default_title()), (&None, "My type".to_owned()));
        assert_eq!((bare.tone(), bare.icon()), (Tone::Info, None));
    }

    #[test]
    fn a_marker_that_is_other_syntax_or_not_plain_text_is_none() {
        for source in [
            "[!note]: /url",
            "[!note]x",
            "[!1note]",
            "\\[!note] escaped",
            "`[!note]` code",
            "[!note](https://example.com) a link",
            "a [!note] later",
        ] {
            assert_eq!(callout(source), None, "{source}");
        }
    }

    #[test]
    fn the_marker_shows_while_the_selection_is_on_the_first_line() {
        let found = callout("[!tip] Title\nbody").unwrap();
        let looks = |selection| found.decorate(selection).into_iter().map(|d| d.look).collect::<Vec<_>>();
        assert_eq!(looks(None), [Look::Icon("flame".to_owned()), Look::Title]);
        assert_eq!(looks(Some(12..12)), [Look::Marker, Look::Title]);
        assert_eq!(looks(Some(14..14)), [Look::Icon("flame".to_owned()), Look::Title]);
        let bare = callout("[!tip]\nbody").unwrap();
        let looks = |selection| bare.decorate(selection).into_iter().map(|d| d.look).collect::<Vec<_>>();
        assert_eq!(looks(None), [Look::Icon("flame".to_owned()), Look::DefaultTitle("Tip".to_owned())]);
        assert_eq!(looks(Some(5..5)), [Look::Marker]);
    }
}
