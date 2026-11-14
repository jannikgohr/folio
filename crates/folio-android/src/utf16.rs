//! Android counts text in UTF-16 units, the editor in bytes.

use folio_editor::{BufferSelection, InputState};

/// The byte offset of a UTF-16 offset. One inside a character, or behind
/// the text, becomes the nearest place before it. A negative one, which
/// Android uses for "none", becomes the start.
pub fn to_bytes(text: &str, units: i32) -> usize {
    let mut left = usize::try_from(units).unwrap_or(0);
    for (at, c) in text.char_indices() {
        if left < c.len_utf16() {
            return at;
        }
        left -= c.len_utf16();
    }
    text.len()
}

/// The UTF-16 offset of a byte offset.
pub fn to_units(text: &str, bytes: usize) -> i32 {
    let mut end = bytes.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].encode_utf16().count() as i32
}

/// What the Java side reported, in the editor's terms.
pub fn state(text: String, anchor: i32, head: i32, compose_start: i32, compose_end: i32) -> InputState {
    let at = |units: i32| to_bytes(&text, units);
    let selection = BufferSelection { anchor: at(anchor), head: at(head) };
    let composing =
        (compose_start >= 0 && compose_end > compose_start).then(|| at(compose_start)..at(compose_end));
    InputState { text, selection, composing }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_convert_both_ways() {
        // One, two and four bytes. The last is two units.
        let text = "aé👍b";
        for (bytes, units) in [(0, 0), (1, 1), (3, 2), (7, 4), (8, 5)] {
            assert_eq!(to_units(text, bytes), units);
            assert_eq!(to_bytes(text, units), bytes);
        }
        // Inside the pair, behind the end and "none".
        assert_eq!(to_bytes(text, 3), 3);
        assert_eq!(to_bytes(text, 99), 8);
        assert_eq!(to_bytes(text, -1), 0);
        assert_eq!(to_units(text, 5), 2);
    }

    #[test]
    fn a_report_becomes_an_input_state() {
        let made = state("é👍b".to_owned(), 3, 1, 1, 3);
        assert_eq!(made.selection, BufferSelection { anchor: 6, head: 2 });
        assert_eq!(made.composing, Some(2..6));
        assert_eq!(state("a".to_owned(), 1, 1, -1, -1).composing, None);
    }
}
