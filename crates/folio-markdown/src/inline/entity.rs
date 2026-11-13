//! HTML character references: `&amp;`, `&#38;` and `&#x26;`.

use std::collections::HashMap;
use std::sync::OnceLock;

fn named() -> &'static HashMap<&'static str, char> {
    static NAMED: OnceLock<HashMap<&'static str, char>> = OnceLock::new();
    NAMED.get_or_init(|| {
        entities::ENTITIES
            .iter()
            // The table also lists legacy forms without a semicolon. The
            // few names that stand for two characters are left out: a
            // reference is one unit of the buffer and maps to one character.
            .filter(|entity| entity.entity.ends_with(';') && entity.characters.chars().count() == 1)
            .filter_map(|entity| Some((entity.entity, entity.characters.chars().next()?)))
            .collect()
    })
}

/// The character reference that starts `text`, which begins with `&`.
/// Returns what it stands for and its length in bytes.
pub(crate) fn entity(text: &str) -> Option<(char, usize)> {
    let end = text.bytes().take(34).position(|b| b == b';')?;
    let body = text.get(1..end)?;
    let decoded = if let Some(number) = body.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) if (1..=6).contains(&hex.len()) => u32::from_str_radix(hex, 16).ok()?,
            None if (1..=7).contains(&number.len()) && number.bytes().all(|b| b.is_ascii_digit()) => {
                number.parse().ok()?
            }
            _ => return None,
        };
        // What is no character becomes U+FFFD. CommonMark does the same to
        // `&#0;`, which stays U+0000 here so that every character has a
        // reference that reads back.
        char::from_u32(code).unwrap_or('\u{FFFD}')
    } else {
        *named().get(&text[..=end])?
    };
    Some((decoded, end + 1))
}

/// Resolve every character reference in `text`.
pub(crate) fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        match entity(rest) {
            Some((decoded, len)) => {
                out.push(decoded);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}
