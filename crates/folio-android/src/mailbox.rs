//! What the keyboard did and the editor has not taken yet.
//!
//! The keyboard works on a copy of the text, on another thread. When the
//! editor replaces that text, anything the keyboard did to the old one
//! in the meantime no longer fits. So each text the editor sends has a
//! number, and what comes back says which text it was done to.

use std::sync::Mutex;

use folio_masonry::KeyboardInput;

#[derive(Default)]
pub struct Mailbox {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    /// The number of the text the keyboard was last sent.
    epoch: i32,
    waiting: Vec<KeyboardInput>,
}

impl Mailbox {
    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The editor sends a new text. Returns its number. What the keyboard
    /// did to the text before is dropped.
    pub fn next_text(&self) -> i32 {
        let mut inner = self.inner();
        inner.waiting.clear();
        inner.epoch += 1;
        inner.epoch
    }

    /// The keyboard did something to the text with the number `epoch`.
    /// Returns whether that is still the text of the editor.
    pub fn put(&self, epoch: i32, input: KeyboardInput) -> bool {
        let mut inner = self.inner();
        if epoch != inner.epoch {
            return false;
        }
        // Of several texts in a row only the last one counts.
        if let (Some(KeyboardInput::Text(_)), KeyboardInput::Text(_)) = (inner.waiting.last(), &input) {
            inner.waiting.pop();
        }
        inner.waiting.push(input);
        true
    }

    /// What the keyboard did since the last call, in order.
    pub fn take(&self) -> Vec<KeyboardInput> {
        std::mem::take(&mut self.inner().waiting)
    }
}

#[cfg(test)]
mod tests {
    use folio_editor::InputState;
    use folio_masonry::SoftKey;

    use super::*;

    fn text(text: &str) -> KeyboardInput {
        KeyboardInput::Text(InputState { text: text.to_owned(), ..InputState::default() })
    }

    #[test]
    fn only_the_last_of_several_texts_is_kept() {
        let mailbox = Mailbox::default();
        let epoch = mailbox.next_text();
        assert!(mailbox.put(epoch, text("a")));
        assert!(mailbox.put(epoch, text("ab")));
        assert!(mailbox.put(epoch, KeyboardInput::Key(SoftKey::Backspace)));
        assert!(mailbox.put(epoch, text("abc")));
        assert_eq!(mailbox.take(), [text("ab"), KeyboardInput::Key(SoftKey::Backspace), text("abc")]);
        assert_eq!(mailbox.take(), []);
    }

    #[test]
    fn what_was_done_to_an_older_text_is_dropped() {
        let mailbox = Mailbox::default();
        let first = mailbox.next_text();
        assert!(mailbox.put(first, text("a")));
        // The editor replaces the text before it took that.
        let second = mailbox.next_text();
        assert_eq!(mailbox.take(), []);
        // The keyboard had not heard of it yet.
        assert!(!mailbox.put(first, text("ab")));
        assert!(mailbox.put(second, text("b")));
        assert_eq!(mailbox.take(), [text("b")]);
    }
}
